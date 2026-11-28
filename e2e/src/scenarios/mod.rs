//! The scenarios: each boots the stick on an empty machine, installs, boots what was installed
//! and checks it.

pub mod desktop;
pub mod installed;
mod online;
mod unattended;

use crate::host::{self, Paths};
use crate::report::Report;
use crate::shell::Shell;
use crate::ssh::Ssh;
use crate::vm::{self, Network, Spec, Stick, Vm};
use crucible::config::Config;
use crucible::secret::{Secret, hash_password};
use quench_core::{Context, Result, bail, err};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

pub const USER: &str = "tester";
pub const PASSWORD: &str = "e2e-user-pass";
pub const PASSPHRASE: &str = "e2e-disk-pass";

#[derive(Debug, Clone, Copy)]
pub struct Scenario {
    pub name: &'static str,
    pub summary: &'static str,
    run: fn(&mut Bench, &mut Report) -> Result<()>,
}

pub const ALL: [Scenario; 3] = [
    Scenario {
        name: "desktop",
        summary: "offline, through the screens: encrypted desktop with Secure Boot, up to Hyprland",
        run: desktop::run,
    },
    Scenario {
        name: "unattended",
        summary: "offline, from the command line: refusals, encrypted minimal system, slow unlock",
        run: unattended::run,
    },
    Scenario {
        name: "online",
        summary: "latest packages from the mirrors, development tools, zsh",
        run: online::run,
    },
];

/// The scenarios of these names, or all of them.
pub fn pick(names: &[String]) -> Result<Vec<Scenario>> {
    if names.is_empty() {
        return Ok(ALL.to_vec());
    }
    names
        .iter()
        .map(|name| {
            ALL.iter()
                .find(|scenario| scenario.name == name)
                .copied()
                .ok_or_else(|| {
                    err!(
                        "unknown scenario '{name}' (known: {})",
                        ALL.map(|s| s.name).join(", ")
                    )
                })
        })
        .collect()
}

#[must_use]
pub fn run(paths: &Paths, scenario: Scenario, keep_disks: bool) -> Report {
    let mut report = Report::new(scenario.name);
    let result = Bench::new(paths, scenario.name).and_then(|mut bench| {
        let result = (scenario.run)(&mut bench, &mut report);
        if result.is_err() {
            bench.capture_failure();
        }
        bench.machine = None;
        result.map(|()| bench.dir)
    });
    match result {
        Ok(dir) => {
            if report.failures.is_empty() && !keep_disks {
                // Logs and screenshots stay; disks are large and only worth keeping to look into
                // a failure.
                let _ = std::fs::remove_file(dir.join("disk.qcow2"));
            }
        }
        Err(error) => report.abort(&format!("{error:?}")),
    }
    report.finish();
    report
}

pub(super) const fn minutes(n: u64) -> Duration {
    Duration::from_secs(n * 60)
}

/// One empty computer and the stick, for one scenario.
#[derive(Debug)]
pub struct Bench {
    paths: Paths,
    pub dir: PathBuf,
    machine: Option<Vm>,
    shell: Shell,
}

impl Bench {
    fn new(paths: &Paths, name: &str) -> Result<Self> {
        if !paths.stick().is_file() {
            bail!("there is no stick yet: run `crucible-e2e stick`");
        }
        let dir = paths.fresh_run(name)?;
        vm::create_disk(&dir.join("disk.qcow2"), 40)?;
        host::fresh_variables(&dir.join("vars.fd"))?;
        Ok(Self {
            paths: paths.clone(),
            dir,
            machine: None,
            shell: Shell::default(),
        })
    }

    fn spec(&self, network: Network, with_stick: bool) -> Spec {
        Spec {
            memory_mib: 8 * 1024,
            cpus: thread::available_parallelism().map_or(4, |n| n.get().min(8)),
            firmware: host::firmware_code(true),
            variables: self.dir.join("vars.fd"),
            disk: self.dir.join("disk.qcow2"),
            keep_disk: false,
            stick: with_stick.then(|| Stick {
                image: self.paths.stick(),
                persist: false,
            }),
            network,
            direct: None,
            shares: Vec::new(),
            // A reboot from the installer ends the machine, which can be seen.
            no_reboot: true,
        }
    }

    pub(super) fn machine(&mut self) -> Result<&mut Vm> {
        self.machine.as_mut().context("no machine is running")
    }

    /// Boots the stick and opens a shell on the live system.
    pub(super) fn boot_stick(&mut self, online: bool) -> Result<()> {
        self.machine = None;
        let network = if online {
            Network::Online {
                ssh_port: vm::free_port()?,
            }
        } else {
            Network::Offline
        };
        let spec = self.spec(network, true);
        // Kept before the login, so that a failure to log in leaves a screenshot.
        let machine = self.machine.insert(Vm::start(&spec, "stick", &self.dir)?);
        self.shell = Shell::login(&mut machine.console, minutes(4))
            .context("the live system gave no shell")?;
        Ok(())
    }

    /// A command on the live system.
    pub(super) fn live(
        &mut self,
        command: &str,
        timeout: Duration,
    ) -> Result<crate::shell::Output> {
        let machine = self.machine.as_mut().context("no machine is running")?;
        self.shell.run(&mut machine.console, command, timeout)
    }

    pub(super) fn live_ok(&mut self, command: &str, timeout: Duration) -> Result<String> {
        let machine = self.machine.as_mut().context("no machine is running")?;
        self.shell.expect(&mut machine.console, command, timeout)
    }

    /// Boots the installed disk, unlocks it after `delay` if it has a passphrase, and waits for
    /// SSH.
    pub(super) fn boot_disk(
        &mut self,
        unlock_after: Option<Duration>,
        report: &Report,
    ) -> Result<Ssh> {
        self.machine = None;
        let port = vm::free_port()?;
        let spec = self.spec(Network::Online { ssh_port: port }, false);
        report.step("booting the installed disk");
        let machine = self.machine.insert(Vm::start(&spec, "disk", &self.dir)?);
        if let Some(delay) = unlock_after {
            // The end of the prompt: typing earlier would be echoed into the log.
            machine
                .serial
                .wait_for(0, "(press TAB", minutes(3))
                .context("no passphrase prompt")?;
            if !delay.is_zero() {
                report.step(&format!(
                    "leaving the passphrase prompt alone for {} s",
                    delay.as_secs()
                ));
                thread::sleep(delay);
            }
            machine.serial.send(&format!("{PASSPHRASE}\n"))?;
        }
        let ssh = Ssh {
            key: self.paths.ssh_key(),
            port,
            user: USER.into(),
            password: PASSWORD.into(),
        };
        ssh.wait(minutes(3))?;
        Ok(ssh)
    }

    /// A configuration for an unattended installation by these tests.
    pub(super) fn config(&self) -> Result<Config> {
        let key = host::ssh_public_key(&self.paths)?;
        let mut config = crate::stick::config(&key);
        config.disk.device = Some("/dev/vda".into());
        config.user.name = USER.into();
        config.user.password_hash =
            Some(hash_password(&Secret::new(PASSWORD)).context("hashing the password")?);
        Ok(config)
    }

    /// Puts a configuration on the live system.
    pub(super) fn upload(&mut self, path: &str, config: &Config) -> Result<()> {
        let text = config.to_toml().map_err(|e| err!("{e}"))?;
        self.live_ok(
            &format!("cat >{path} <<'CRUCIBLE_E2E'\n{text}CRUCIBLE_E2E"),
            minutes(1),
        )?;
        Ok(())
    }

    /// Installs from a configuration on the live system, and notes how long it took.
    pub(super) fn install(&mut self, path: &str, report: &mut Report) -> Result<bool> {
        report.step("installing");
        let started = Instant::now();
        let output = self.live(
            &format!("crucible install --config {path} --yes >/root/install.log 2>&1 || {{ tail -25 /root/install.log; false; }}"),
            minutes(20),
        )?;
        let installed = report.check(
            "the installation succeeds",
            output.status == 0,
            &output.text,
        );
        if installed {
            report.note(format!(
                "installed in {}",
                crucible::exec::elapsed(started.elapsed())
            ));
        }
        Ok(installed)
    }

    /// Saves what can be seen of a machine that did something unexpected.
    fn capture_failure(&mut self) {
        if let Ok(screen) = self.screen() {
            let _ = std::fs::write(self.dir.join("failure-screen.txt"), screen);
        }
        if let Some(machine) = &mut self.machine {
            let _ = machine.screenshot("failure");
        }
    }

    /// The text on the first console of the live system.
    pub(super) fn screen(&mut self) -> Result<String> {
        self.live_ok(
            "fold -b -w \"$(stty size </dev/tty1 | cut -d' ' -f2)\" /dev/vcs1",
            Duration::from_secs(20),
        )
    }

    /// Waits for the installer's screen to satisfy `wanted`, and returns it.
    pub(super) fn wait_screen(
        &mut self,
        what: &str,
        timeout: Duration,
        wanted: impl Fn(&str) -> bool,
    ) -> Result<String> {
        let started = Instant::now();
        loop {
            let screen = self.screen()?;
            if wanted(&screen) {
                return Ok(screen);
            }
            if started.elapsed() > timeout {
                bail!(
                    "waiting for {what}; the screen shows:\n{}",
                    screen.trim_end()
                );
            }
            thread::sleep(Duration::from_millis(500));
        }
    }
}
