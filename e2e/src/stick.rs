//! Making the stick: `make-usb.sh` run on a virtual Arch system onto a virtual USB stick.
//!
//! The builder is the official Arch ISO, so the host needs no root and no `archiso`. Its disk,
//! with the downloaded packages, is kept between runs.

use crate::host::{self, Paths};
use crate::report::Report;
use crate::shell::{Output, Shell};
use crate::vm::{self, DirectBoot, Network, Share, Spec, Stick, Vm};
use crucible::config::{Config, Profile};
use quench_core::{Context, Result, bail, err};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

/// The hostname the stick's configuration sets.
pub const HOSTNAME: &str = "crucible-e2e";
/// Packages of the stick's configuration beyond the usual sets.
pub const EXTRA: &str = "htop";
/// Makes the installed system talk on the serial line, where the tests listen.
pub const KERNEL_PARAMS: [&str; 2] = ["console=tty0", "console=ttyS0,115200"];

const TARGET: &str = "x86_64-unknown-linux-gnu";
/// Large enough for the ISO with everything on it.
const STICK_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const BUILD_LIMIT: Duration = Duration::from_mins(45);

const SETUP: &str = r"#!/bin/bash
# Prepares the live system of the builder.
set -euo pipefail
pacman -Sy --noconfirm --needed archlinux-keyring
# The ISO may be weeks old: a full upgrade, keeping the running kernel and its modules. The
# kernel's hooks complain, which does not matter here.
pacman -Su --noconfirm --needed --ignore linux archiso git base-devel rustup
id builder &>/dev/null || useradd --create-home --home-dir /build/home builder
echo 'builder ALL=(ALL) NOPASSWD: ALL' >/etc/sudoers.d/builder
runuser -l builder -c 'rustup default stable'
mkdir -p /build/cache /build/tmp /build/proj
rm -rf /build/proj/scripts
cp -r /share/scripts /build/proj/
chown -R builder:builder /build/proj /build/cache /build/tmp /build/home
";

/// The configuration the stick starts from. The tests rely on all of it.
pub fn config(public_key: &str) -> Config {
    let mut config = Config::default();
    config.system.hostname = HOSTNAME.into();
    config.system.timezone = "Europe/Warsaw".into();
    config.system.ssh = true;
    config.boot.kernel_params = KERNEL_PARAMS.map(String::from).to_vec();
    config.user.authorized_keys = vec![public_key.into()];
    config.packages.profile = Profile::Desktop;
    config.packages.extra = vec![EXTRA.into()];
    config
}

/// The installer, linked statically so that it runs on any live system.
fn build_installer(paths: &Paths) -> Result<PathBuf> {
    host::run(
        Command::new("cargo")
            .current_dir(&paths.project)
            .env("RUSTFLAGS", "-C target-feature=+crt-static")
            .args([
                "build",
                "--release",
                "--package",
                "crucible",
                "--target",
                TARGET,
            ])
            .arg("--target-dir")
            .arg(paths.project.join("target")),
    )?;
    Ok(paths
        .project
        .join("target")
        .join(TARGET)
        .join("release/crucible"))
}

/// What the stick depends on, as one checksum per file.
fn fingerprint(files: &[PathBuf]) -> Result<String> {
    host::run(Command::new("sha256sum").args(files))
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    fs::copy(from, to).with_context(|| format!("copying {}", from.display()))?;
    Ok(())
}

/// Fills the directory the builder mounts.
fn fill_share(paths: &Paths, share: &Path, installer: &Path) -> Result<Vec<PathBuf>> {
    if share.exists() {
        fs::remove_dir_all(share)?;
    }
    fs::create_dir_all(share.join("scripts"))?;
    let mut inputs = Vec::new();
    copy(installer, &share.join("crucible"))?;
    inputs.push(share.join("crucible"));
    for script in ["build-iso.sh", "write-usb.sh", "make-usb.sh"] {
        let to = share.join("scripts").join(script);
        copy(&paths.project.join("scripts").join(script), &to)?;
        inputs.push(to);
    }
    let key = host::ssh_public_key(paths)?;
    let config = config(&key).to_toml().map_err(|e| err!("{e}"))?;
    fs::write(share.join("e2e.toml"), config)?;
    inputs.push(share.join("e2e.toml"));
    fs::write(share.join("setup.sh"), SETUP)?;
    inputs.push(share.join("setup.sh"));
    let mirrors = Path::new("/etc/pacman.d/mirrorlist");
    if mirrors.is_file() {
        copy(mirrors, &share.join("mirrorlist"))?;
    }
    Ok(inputs)
}

/// The kernel, initramfs and boot parameters of the official ISO.
fn direct_boot(iso: &Path, into: &Path) -> Result<DirectBoot> {
    if into.exists() {
        // The files come out of the ISO read-only; the directories must be writable to go.
        host::run(Command::new("chmod").args(["-R", "u+w"]).arg(into))?;
        fs::remove_dir_all(into)?;
    }
    fs::create_dir_all(into)?;
    host::run(
        Command::new("bsdtar")
            .arg("-xf")
            .arg(iso)
            .arg("-C")
            .arg(into)
            .args([
                "arch/boot/x86_64/vmlinuz-linux",
                "arch/boot/x86_64/initramfs-linux.img",
                "loader/entries/01-archiso-linux.conf",
            ]),
    )?;
    let entry = fs::read_to_string(into.join("loader/entries/01-archiso-linux.conf"))?;
    let search = search_parameter(&entry)
        .ok_or_else(|| err!("the ISO's boot entry names no archisosearchuuid"))?;
    Ok(DirectBoot {
        kernel: into.join("arch/boot/x86_64/vmlinuz-linux"),
        initrd: into.join("arch/boot/x86_64/initramfs-linux.img"),
        cmdline: format!("archisobasedir=arch {search} console=ttyS0,115200 cow_spacesize=8G"),
        cdrom: iso.to_path_buf(),
    })
}

/// The parameter by which the initramfs finds its ISO.
#[must_use]
pub fn search_parameter(entry: &str) -> Option<String> {
    entry
        .split_whitespace()
        .find(|word| word.starts_with("archisosearchuuid="))
        .map(str::to_string)
}

/// Whether the stick that exists was made from what is there now.
fn current(paths: &Paths, stamp: &str) -> bool {
    paths.stick().is_file()
        && fs::read_to_string(paths.builder().join("stick.stamp")).is_ok_and(|old| old == stamp)
}

/// Makes the stick, unless one made from the same installer, scripts and configuration exists.
/// Returns the report of the build, or `None` when there was nothing to do.
pub fn ensure(paths: &Paths, rebuild: bool) -> Result<Option<Report>> {
    println!("building the installer");
    let installer = build_installer(paths)?;
    let builder = paths.builder();
    let share = builder.join("share");
    let inputs = fill_share(paths, &share, &installer)?;
    let stamp = fingerprint(&inputs)?;
    if !rebuild && current(paths, &stamp) {
        println!("the stick is up to date ({})", paths.stick().display());
        return Ok(None);
    }
    let mut report = Report::new("stick");
    if let Err(error) = build(paths, &share, &stamp, &mut report) {
        report.abort(&format!("{error:?}"));
    }
    report.finish();
    Ok(Some(report))
}

/// How the builder is put together, with a blank stick of its own to write.
fn builder_spec(paths: &Paths, share: &Path, run: &Path, image: &Path) -> Result<Spec> {
    let builder = paths.builder();
    let iso = host::base_iso(paths)?;
    let disk = builder.join("disk.qcow2");
    // A run that did not shut the builder down may leave half written files anywhere on it. It
    // holds only what can be downloaded again.
    let clean = builder.join("disk.clean");
    if disk.is_file() && !(clean.is_file() && vm::disk_is_sound(&disk)) {
        println!("the builder was not shut down cleanly, giving it a new disk");
        fs::remove_file(&disk)?;
    }
    if !disk.is_file() {
        vm::create_disk(&disk, 80)?;
    }
    let variables = run.join("vars.fd");
    host::fresh_variables(&variables)?;
    File::create(image)?.set_len(STICK_BYTES)?;

    let mut shares = vec![Share {
        tag: "share",
        path: share.to_path_buf(),
        read_only: false,
    }];
    // An Arch host lends its package cache, which saves most of the downloads.
    let cache = PathBuf::from("/var/cache/pacman/pkg");
    if cache.is_dir() {
        shares.push(Share {
            tag: "hostpkg",
            path: cache,
            read_only: true,
        });
    }
    Ok(Spec {
        memory_mib: 12 * 1024,
        cpus: thread::available_parallelism().map_or(4, |n| n.get().min(16)),
        firmware: host::firmware_code(false),
        variables,
        disk,
        keep_disk: true,
        stick: Some(Stick {
            image: image.to_path_buf(),
            persist: true,
        }),
        network: Network::Online {
            ssh_port: vm::free_port()?,
        },
        direct: Some(direct_boot(&iso, &builder.join("boot"))?),
        shares,
        no_reboot: true,
    })
}

/// The booted builder with a shell on it.
#[derive(Debug)]
struct Builder {
    machine: Vm,
    shell: Shell,
}

impl Builder {
    fn run(&mut self, command: &str, minutes: u64) -> Result<Output> {
        self.shell.run(
            &mut self.machine.serial,
            command,
            Duration::from_secs(minutes * 60),
        )
    }

    fn expect(&mut self, command: &str, minutes: u64) -> Result<String> {
        self.shell.expect(
            &mut self.machine.serial,
            command,
            Duration::from_secs(minutes * 60),
        )
    }

    /// Mounts what the host shares and installs the tools of the build.
    fn prepare(&mut self, lends_cache: bool, report: &Report) -> Result<()> {
        let mut mounts = String::from(
            "set -e\nmkdir -p /share /build\n\
             mount -t 9p -o trans=virtio,version=9p2000.L,msize=1048576 share /share\n",
        );
        if lends_cache {
            mounts.push_str(
                "mount -t 9p -o trans=virtio,version=9p2000.L,msize=1048576,ro hostpkg \
                 /var/cache/pacman/pkg\n",
            );
        }
        mounts.push_str(
            "{ blkid /dev/vda >/dev/null && { e2fsck -p /dev/vda >/dev/null || [ $? -le 1 ]; }; } || mkfs.ext4 -qF /dev/vda\n\
             mount /dev/vda /build\n\
             [ ! -f /share/mirrorlist ] || cp /share/mirrorlist /etc/pacman.d/mirrorlist\n\
             systemctl is-system-running --wait || true",
        );
        self.expect(&mounts, 5)?;
        report.step("preparing the builder");
        self.expect(
            "bash /share/setup.sh >/share/setup.log 2>&1 || { tail -30 /share/setup.log; false; }",
            20,
        )?;
        Ok(())
    }

    /// The only USB stick of the builder.
    fn usb_device(&mut self) -> Result<String> {
        let found = self.expect(
            "lsblk --nodeps --noheadings --paths --output NAME,TRAN | \
             awk '$2 == \"usb\" { print $1 }'",
            1,
        )?;
        let device = found.trim();
        if device.is_empty() || device.contains('\n') {
            bail!("expected exactly one USB stick in the builder, found '{device}'");
        }
        Ok(device.to_string())
    }

    /// What `write-usb.sh` must never do.
    fn refusals(&mut self, usb: &str, report: &mut Report) -> Result<()> {
        let write = "runuser -u builder -- /build/proj/scripts/write-usb.sh";
        // The disk the builder keeps its files on.
        let refused = self.run(&format!("{write} --check /dev/vda"), 1)?;
        report.check(
            "write-usb refuses a disk that is not a USB stick",
            refused.status != 0 && refused.text.contains("neither a USB nor a removable"),
            &refused.text,
        );
        self.expect("truncate -s 1M /build/tmp/small.iso", 1)?;
        let unconfirmed = self.run(&format!("echo no | {write} /build/tmp/small.iso {usb}"), 1)?;
        report.check(
            "write-usb writes nothing without confirmation",
            unconfirmed.status != 0 && unconfirmed.text.contains("not confirmed"),
            &unconfirmed.text,
        );
        Ok(())
    }

    /// Prepares the builder, tries what must be refused and writes the stick.
    fn make(
        &mut self,
        share: &Path,
        run: &Path,
        lends_cache: bool,
        report: &mut Report,
    ) -> Result<()> {
        self.prepare(lends_cache, report)?;
        let usb = self.usb_device()?;
        self.refusals(&usb, report)?;
        report.step("make-usb.sh: building the ISO and writing the stick");
        let log = self.make_stick(&usb, share, report);
        if share.join("build.log").is_file() {
            fs::copy(share.join("build.log"), run.join("build.log"))?;
        }
        report.contains(
            "make-usb builds the ISO and reads the stick back",
            &log?,
            "boots in UEFI mode",
        );
        Ok(())
    }

    /// The same shutdown a user would do, so that the stick and the disk hold everything.
    fn shut_down(&mut self) -> Result<()> {
        self.machine
            .serial
            .send("sync; umount /build; poweroff -f\n")?;
        self.machine.wait_exit(Duration::from_secs(180))
    }

    /// Runs `make-usb.sh` on `usb` and returns what it printed.
    fn make_stick(&mut self, usb: &str, share: &Path, report: &Report) -> Result<String> {
        self.expect(
            &format!(
                "rm -f /share/status /share/build.log\n\
                 cd /build/proj && (echo {usb} | runuser -u builder -- env HOME=/build/home \
                 TMPDIR=/build/tmp ./scripts/make-usb.sh {usb} --binary /share/crucible \
                 --cache /build/cache --config /share/e2e.toml >/share/build.log 2>&1; \
                 echo $? >/share/status) >/dev/null 2>&1 &"
            ),
            1,
        )?;
        watch(share, report)
    }
}

fn build(paths: &Paths, share: &Path, stamp: &str, report: &mut Report) -> Result<()> {
    let run = paths.fresh_run("stick")?;
    let builder_dir = paths.builder();
    // The stick is made beside the old one, which stays until this one is good.
    let image = builder_dir.join("stick.img.part");
    let _ = fs::remove_file(builder_dir.join("stick.stamp"));
    let spec = builder_spec(paths, share, &run, &image)?;
    let lends_cache = spec.shares.iter().any(|s| s.tag == "hostpkg");

    report.step("booting the builder");
    let mut machine = Vm::start(&spec, "builder", &run)?;
    let shell = Shell::login(&mut machine.serial, Duration::from_secs(240))?;
    let mut builder = Builder { machine, shell };
    let clean = builder_dir.join("disk.clean");
    let _ = fs::remove_file(&clean);
    let made = builder.make(share, &run, lends_cache, report);
    // Also after a failure, so that the downloads survive it.
    let shut_down = builder.shut_down();
    if shut_down.is_ok() {
        File::create(clean)?;
    }
    made?;
    shut_down?;
    if report.failures.is_empty() {
        fs::rename(&image, paths.stick())?;
        fs::write(builder_dir.join("stick.stamp"), stamp)?;
    }
    Ok(())
}

/// Follows the build until its exit status appears, showing its stages.
fn watch(share: &Path, report: &Report) -> Result<String> {
    let started = Instant::now();
    let mut shown = 0;
    loop {
        let status = fs::read_to_string(share.join("status")).unwrap_or_default();
        let log = String::from_utf8_lossy(&fs::read(share.join("build.log")).unwrap_or_default())
            .into_owned();
        let stages = stages(&log);
        for stage in stages.iter().skip(shown) {
            report.step(stage);
        }
        shown = stages.len();
        if status.ends_with('\n') {
            if status.trim() != "0" {
                let lines: Vec<&str> = log.lines().collect();
                bail!(
                    "make-usb.sh failed:\n{}",
                    lines[lines.len().saturating_sub(30)..].join("\n")
                );
            }
            return Ok(log);
        }
        if started.elapsed() > BUILD_LIMIT {
            bail!(
                "the build took longer than {} minutes",
                BUILD_LIMIT.as_secs() / 60
            );
        }
        thread::sleep(Duration::from_secs(5));
    }
}

/// The headlines `build-iso.sh` prints.
#[must_use]
pub fn stages(log: &str) -> Vec<String> {
    log.lines()
        .filter_map(|line| line.strip_prefix("\x1b[1;36m==> "))
        .map(|line| line.trim_end_matches("\x1b[0m").to_string())
        .collect()
}
