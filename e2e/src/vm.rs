//! A QEMU guest: how it is put together, its serial lines, its keyboard and its screen.

use quench_core::{Context, Result, bail, err};
use quench_serde::{Value, json};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// How long QEMU may take to open its sockets.
const START: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Network {
    /// No network card at all.
    Offline,
    /// The host's network, with the guest's SSH port reachable on this host port.
    Online { ssh_port: u16 },
}

/// A kernel started by QEMU itself, with the ISO it belongs to.
#[derive(Debug, Clone)]
pub struct DirectBoot {
    pub kernel: PathBuf,
    pub initrd: PathBuf,
    pub cmdline: String,
    pub cdrom: PathBuf,
}

/// A host directory the guest can mount over 9p.
#[derive(Debug, Clone)]
pub struct Share {
    pub tag: &'static str,
    pub path: PathBuf,
    pub read_only: bool,
}

#[derive(Debug, Clone)]
pub struct Stick {
    pub image: PathBuf,
    /// Keep what the guest writes. Otherwise the image stays as it is.
    pub persist: bool,
}

/// Everything about a guest.
#[derive(Debug, Clone)]
pub struct Spec {
    pub memory_mib: u32,
    pub cpus: usize,
    pub firmware: PathBuf,
    /// The firmware variables, kept across runs of one installed machine.
    pub variables: PathBuf,
    /// A qcow2 disk, seen as `/dev/vda`.
    pub disk: PathBuf,
    /// The disk outlives the run, so what the guest flushes must reach the host's disk.
    pub keep_disk: bool,
    /// A USB stick, booted first when present.
    pub stick: Option<Stick>,
    pub network: Network,
    pub direct: Option<DirectBoot>,
    pub shares: Vec<Share>,
    /// Exit instead of rebooting.
    pub no_reboot: bool,
}

/// QEMU takes commas as separators; a doubled comma is a comma.
fn escaped(path: &Path) -> String {
    path.display().to_string().replace(',', ",,")
}

impl Spec {
    /// The command line, with the sockets in `sockets`.
    #[must_use]
    pub fn args(&self, sockets: &Path) -> Vec<String> {
        let socket = |name: &str| escaped(&sockets.join(name));
        let mut args: Vec<String> = Vec::new();
        let mut add = |flag: &str, value: String| {
            args.push(flag.into());
            args.push(value);
        };
        add("-machine", "q35,accel=kvm,smm=on".into());
        add("-cpu", "host".into());
        add("-smp", self.cpus.to_string());
        add("-m", self.memory_mib.to_string());
        add("-display", "none".into());
        add("-run-with", "exit-with-parent=on".into());
        add(
            "-global",
            "driver=cfi.pflash01,property=secure,value=on".into(),
        );
        add(
            "-drive",
            format!(
                "if=pflash,format=raw,readonly=on,file={}",
                escaped(&self.firmware)
            ),
        );
        add(
            "-drive",
            format!("if=pflash,format=raw,file={}", escaped(&self.variables)),
        );
        // A throwaway disk need not survive anything, and is much faster for it.
        let cache = if self.keep_disk {
            "writeback"
        } else {
            "unsafe"
        };
        add(
            "-drive",
            format!(
                "if=none,id=disk,format=qcow2,cache={cache},file={}",
                escaped(&self.disk)
            ),
        );
        add("-device", "virtio-blk-pci,drive=disk,bootindex=2".into());
        add("-device", "virtio-vga".into());
        add(
            "-chardev",
            format!(
                "socket,id=serial,server=on,wait=off,path={}",
                socket("serial")
            ),
        );
        add("-serial", "chardev:serial".into());
        // A virtio console gets a login prompt on every systemd system, unasked.
        add(
            "-chardev",
            format!(
                "socket,id=console,server=on,wait=off,path={}",
                socket("console")
            ),
        );
        add("-device", "virtio-serial-pci".into());
        add("-device", "virtconsole,chardev=console".into());
        add("-qmp", format!("unix:{},server=on,wait=off", socket("qmp")));
        self.attachments(&mut args);
        args
    }

    /// The stick, the network, a kernel and shared directories.
    fn attachments(&self, args: &mut Vec<String>) {
        let mut add = |flag: &str, value: String| {
            args.push(flag.into());
            args.push(value);
        };
        if let Some(stick) = &self.stick {
            let mode = if stick.persist { "off" } else { "on" };
            add("-device", "qemu-xhci".into());
            add(
                "-drive",
                format!(
                    "if=none,id=stick,format=raw,cache=unsafe,snapshot={mode},file={}",
                    escaped(&stick.image)
                ),
            );
            add(
                "-device",
                "usb-storage,drive=stick,removable=on,bootindex=1".into(),
            );
        }
        match &self.network {
            Network::Offline => add("-nic", "none".into()),
            Network::Online { ssh_port } => add(
                "-nic",
                format!("user,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:{ssh_port}-:22"),
            ),
        }
        if let Some(direct) = &self.direct {
            add("-kernel", direct.kernel.display().to_string());
            add("-initrd", direct.initrd.display().to_string());
            add("-append", direct.cmdline.clone());
            add(
                "-drive",
                format!(
                    "if=none,id=cd,media=cdrom,readonly=on,file={}",
                    escaped(&direct.cdrom)
                ),
            );
            add("-device", "ide-cd,drive=cd,bus=ide.0".into());
        }
        for share in &self.shares {
            let read_only = if share.read_only { ",readonly=on" } else { "" };
            add(
                "-virtfs",
                format!(
                    "local,security_model=none,mount_tag={},path={}{read_only}",
                    share.tag,
                    escaped(&share.path)
                ),
            );
        }
        if self.no_reboot {
            args.push("-no-reboot".into());
        }
    }
}

/// A host port nothing listens on at the moment.
pub fn free_port() -> Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).context("finding a free port")?;
    Ok(listener.local_addr()?.port())
}

#[derive(Debug, Default)]
struct Received {
    bytes: Vec<u8>,
    closed: bool,
}

/// One serial line of a guest. Everything it says is kept, and written to a log.
#[derive(Debug)]
pub struct Channel {
    writer: UnixStream,
    received: Arc<(Mutex<Received>, Condvar)>,
}

impl Channel {
    pub fn new(stream: UnixStream, log: &Path) -> Result<Self> {
        let mut reader = stream.try_clone()?;
        let mut log = File::create(log).with_context(|| format!("creating {}", log.display()))?;
        let received = Arc::new((Mutex::new(Received::default()), Condvar::new()));
        let shared = Arc::clone(&received);
        // Always reading: a guest blocks when nobody takes what it prints.
        thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            loop {
                let count = reader.read(&mut buffer).unwrap_or(0);
                let (state, changed) = &*shared;
                let Ok(mut state) = state.lock() else { return };
                if count == 0 {
                    state.closed = true;
                    changed.notify_all();
                    return;
                }
                state.bytes.extend_from_slice(&buffer[..count]);
                let _ = log.write_all(&buffer[..count]);
                changed.notify_all();
            }
        });
        Ok(Self {
            writer: stream,
            received,
        })
    }

    pub fn send(&mut self, text: &str) -> Result<()> {
        self.writer
            .write_all(text.as_bytes())
            .context("writing to the serial line")
    }

    /// The place in the output that what comes next starts at.
    #[must_use]
    pub fn position(&self) -> usize {
        self.received.0.lock().map_or(0, |state| state.bytes.len())
    }

    /// Waits until the output after `from` satisfies `found`, and returns that output.
    pub fn wait<T>(
        &self,
        from: usize,
        timeout: Duration,
        mut found: impl FnMut(&str) -> Option<T>,
    ) -> Result<T> {
        let (state, changed) = &*self.received;
        let deadline = Instant::now() + timeout;
        let mut state = state.lock().map_err(|_| err!("the reader thread failed"))?;
        loop {
            let text = String::from_utf8_lossy(state.bytes.get(from..).unwrap_or_default());
            if let Some(value) = found(&text) {
                return Ok(value);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if state.closed || left.is_zero() {
                let tail: String = {
                    let chars: Vec<char> = text.chars().collect();
                    chars[chars.len().saturating_sub(800)..].iter().collect()
                };
                let why = if state.closed {
                    "the machine stopped"
                } else {
                    "timed out"
                };
                bail!("{why} waiting for the serial line; it ended with:\n{tail}");
            }
            state = changed
                .wait_timeout(state, left)
                .map_err(|_| err!("the reader thread failed"))?
                .0;
        }
    }

    pub fn wait_for(&self, from: usize, needle: &str, timeout: Duration) -> Result<()> {
        self.wait(from, timeout, |text| text.contains(needle).then_some(()))
            .with_context(|| format!("waiting for '{needle}'"))
    }

    /// Waits until nothing has been said for `quiet`.
    pub fn settle(&self, quiet: Duration, limit: Duration) {
        let started = Instant::now();
        let mut last = self.position();
        let mut since = Instant::now();
        while started.elapsed() < limit && since.elapsed() < quiet {
            thread::sleep(Duration::from_millis(100));
            let now = self.position();
            if now != last {
                last = now;
                since = Instant::now();
            }
        }
    }
}

/// The keys that type `c` on a US keyboard.
#[must_use]
pub fn keys_for(c: char) -> Option<Vec<String>> {
    const PLAIN: [(char, &str); 13] = [
        (' ', "spc"),
        ('\n', "ret"),
        ('-', "minus"),
        ('=', "equal"),
        ('/', "slash"),
        ('.', "dot"),
        (',', "comma"),
        (';', "semicolon"),
        ('\'', "apostrophe"),
        ('\\', "backslash"),
        ('[', "bracket_left"),
        (']', "bracket_right"),
        ('`', "grave_accent"),
    ];
    const SHIFTED: [(char, &str); 20] = [
        ('_', "minus"),
        ('+', "equal"),
        ('?', "slash"),
        ('>', "dot"),
        ('<', "comma"),
        (':', "semicolon"),
        ('"', "apostrophe"),
        ('|', "backslash"),
        ('~', "grave_accent"),
        ('!', "1"),
        ('@', "2"),
        ('#', "3"),
        ('$', "4"),
        ('%', "5"),
        ('^', "6"),
        ('&', "7"),
        ('*', "8"),
        ('(', "9"),
        (')', "0"),
        ('{', "bracket_left"),
    ];
    let find = |table: &[(char, &str)]| {
        table
            .iter()
            .find(|(key, _)| *key == c)
            .map(|(_, code)| (*code).to_string())
    };
    if c.is_ascii_lowercase() || c.is_ascii_digit() {
        Some(vec![c.to_string()])
    } else if c.is_ascii_uppercase() {
        Some(vec!["shift".into(), c.to_ascii_lowercase().to_string()])
    } else if c == '}' {
        Some(vec!["shift".into(), "bracket_right".into()])
    } else if let Some(code) = find(&PLAIN) {
        Some(vec![code])
    } else {
        find(&SHIFTED).map(|code| vec!["shift".into(), code])
    }
}

/// QEMU's machine protocol.
#[derive(Debug)]
struct Qmp {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl Qmp {
    fn new(stream: UnixStream) -> Result<Self> {
        stream.set_read_timeout(Some(START))?;
        let mut qmp = Self {
            writer: stream.try_clone()?,
            reader: BufReader::new(stream),
        };
        qmp.line()?;
        qmp.execute("qmp_capabilities", &json!({}))?;
        Ok(qmp)
    }

    fn line(&mut self) -> Result<Value> {
        let mut line = String::new();
        if self.reader.read_line(&mut line)? == 0 {
            bail!("QEMU closed the control connection");
        }
        quench_serde::json::parse(&line).context("reading QEMU's answer")
    }

    fn execute(&mut self, command: &str, arguments: &Value) -> Result<Value> {
        let request = json!({"execute": command, "arguments": arguments.clone()});
        writeln!(self.writer, "{}", quench_serde::json::to_string(&request))?;
        loop {
            let answer = self.line()?;
            if answer.get("error").is_some() {
                bail!(
                    "QEMU refused {command}: {}",
                    quench_serde::json::to_string(&answer)
                );
            }
            // Anything else is an event.
            if let Some(result) = answer.get("return") {
                return Ok(result.clone());
            }
        }
    }
}

/// A running guest. It is stopped when dropped.
#[derive(Debug)]
pub struct Vm {
    child: Child,
    qmp: Qmp,
    /// `ttyS0`
    pub serial: Channel,
    /// `hvc0`
    pub console: Channel,
    sockets: PathBuf,
    dir: PathBuf,
}

fn connect(path: &Path, child: &mut Child, log: &Path) -> Result<UnixStream> {
    let started = Instant::now();
    loop {
        match UnixStream::connect(path) {
            Ok(stream) => return Ok(stream),
            Err(error) => {
                if let Some(status) = child.try_wait()? {
                    bail!(
                        "QEMU stopped ({status}): {}",
                        fs::read_to_string(log).unwrap_or_default().trim()
                    );
                }
                if started.elapsed() > START {
                    bail!("QEMU did not open {}: {error}", path.display());
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

impl Vm {
    /// Starts a guest. `name` tells its logs apart from those of others in `dir`.
    pub fn start(spec: &Spec, name: &str, dir: &Path) -> Result<Self> {
        // Socket paths are limited to about 100 characters, so they get a short directory.
        let runtime =
            std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let sockets = runtime.join(format!("crucible-e2e-{}-{name}", std::process::id()));
        fs::create_dir_all(&sockets)?;
        let log = dir.join(format!("{name}-qemu.log"));
        let output = File::create(&log)?;
        let mut child = Command::new("qemu-system-x86_64")
            .args(spec.args(&sockets))
            .stdin(Stdio::null())
            .stdout(output.try_clone()?)
            .stderr(output)
            .spawn()
            .context("starting QEMU")?;
        let serial = connect(&sockets.join("serial"), &mut child, &log)?;
        let console = connect(&sockets.join("console"), &mut child, &log)?;
        let qmp = connect(&sockets.join("qmp"), &mut child, &log)?;
        Ok(Self {
            serial: Channel::new(serial, &dir.join(format!("{name}-serial.log")))?,
            console: Channel::new(console, &dir.join(format!("{name}-console.log")))?,
            qmp: Qmp::new(qmp)?,
            child,
            sockets,
            dir: dir.to_path_buf(),
        })
    }

    /// Presses keys together, such as `["ctrl", "alt", "f2"]`.
    pub fn press(&mut self, keys: &[&str]) -> Result<()> {
        let keys: Vec<Value> = keys
            .iter()
            .map(|key| json!({"type": "qcode", "data": (*key)}))
            .collect();
        self.qmp
            .execute("send-key", &json!({"keys": keys, "hold-time": 30}))?;
        thread::sleep(Duration::from_millis(60));
        Ok(())
    }

    /// Types on the guest's keyboard.
    pub fn type_text(&mut self, text: &str) -> Result<()> {
        for c in text.chars() {
            let keys = keys_for(c).ok_or_else(|| err!("no key types '{c}'"))?;
            let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
            self.press(&keys)?;
        }
        Ok(())
    }

    /// Saves the screen as `<name>.png` in the run's directory.
    pub fn screenshot(&mut self, name: &str) -> Result<PathBuf> {
        let path = self.dir.join(format!("{name}.png"));
        self.qmp.execute(
            "screendump",
            &json!({"filename": (path.display().to_string()), "format": "png"}),
        )?;
        Ok(path)
    }

    /// Waits for the guest to end by itself.
    pub fn wait_exit(&mut self, timeout: Duration) -> Result<()> {
        let started = Instant::now();
        while self.child.try_wait()?.is_none() {
            if started.elapsed() > timeout {
                bail!("the machine is still running");
            }
            thread::sleep(Duration::from_millis(200));
        }
        Ok(())
    }
}

impl Drop for Vm {
    fn drop(&mut self) {
        // It may have ended already.
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.sockets);
    }
}

/// Whether `qemu-img` finds a qcow2 disk usable. Space lost to leaks does no harm.
#[must_use]
pub fn disk_is_sound(path: &Path) -> bool {
    Command::new("qemu-img")
        .args(["check", "-q"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| matches!(status.code(), Some(0 | 3)))
}

/// An empty qcow2 disk of `gib` GiB.
pub fn create_disk(path: &Path, gib: u32) -> Result<()> {
    crate::host::run(
        Command::new("qemu-img")
            .args(["create", "-q", "-f", "qcow2"])
            .arg(path)
            .arg(format!("{gib}G")),
    )?;
    Ok(())
}
