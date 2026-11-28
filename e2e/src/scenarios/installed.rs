//! What every installed system must be like.

use super::{PASSPHRASE, PASSWORD, USER};
use crate::report::Report;
use crate::ssh::Ssh;
use crate::stick::{EXTRA, HOSTNAME};
use quench_core::Result;

#[derive(Debug, Clone, Copy)]
pub(super) struct Expected {
    pub encrypted: bool,
    pub secure_boot: bool,
    pub desktop: bool,
    pub dev_tools: bool,
    /// The package databases were downloaded.
    pub online: bool,
    pub shell: &'static str,
    pub locale: &'static str,
    pub keymap: &'static str,
}

impl Default for Expected {
    fn default() -> Self {
        Self {
            encrypted: false,
            secure_boot: false,
            desktop: false,
            dev_tools: false,
            online: false,
            shell: "bash",
            locale: "en_US.UTF-8",
            keymap: "us",
        }
    }
}

/// The files of `sbctl verify` on the EFI partition that lack a signature, if it checked any.
#[must_use]
pub fn unsigned(verify: &str) -> Option<Vec<&str>> {
    let efi: Vec<&str> = verify
        .lines()
        .filter(|line| line.contains("/boot/EFI/"))
        .collect();
    (!efi.is_empty()).then(|| {
        efi.into_iter()
            .filter(|line| !line.contains("is signed"))
            .collect()
    })
}

fn system(ssh: &Ssh, report: &mut Report, expected: &Expected) -> Result<()> {
    let state = ssh.run("systemctl is-system-running --wait || systemctl --failed --no-legend")?;
    report.equals(
        "the system runs with no failed unit",
        &state.text,
        "running",
    );
    let hostname = ssh.run("hostnamectl hostname")?;
    report.equals("hostname", &hostname.text, HOSTNAME);
    let zone = ssh.run("timedatectl show -p Timezone --value")?;
    report.equals("time zone", &zone.text, "Europe/Warsaw");
    let locale = ssh.run("cat /etc/locale.conf; echo $LANG")?;
    report.equals(
        "locale",
        &locale.text,
        &format!("LANG={0}\n{0}", expected.locale),
    );
    let keymap = ssh.run("cat /etc/vconsole.conf")?;
    report.equals(
        "console keymap",
        &keymap.text,
        &format!("KEYMAP={}", expected.keymap),
    );
    let shell = ssh.run(&format!("getent passwd {USER} | cut -d: -f7"))?;
    report.equals(
        "login shell",
        &shell.text,
        &format!("/usr/bin/{}", expected.shell),
    );
    let root = ssh.sudo("passwd -S root")?;
    report.contains("root is locked", &root.text, "root L");
    // After an offline installation pacman also complains that it has no package databases yet.
    let extra = ssh.run(&format!("pacman -Qq {EXTRA} 2>/dev/null"))?;
    report.equals("the extra package is installed", &extra.text, EXTRA);
    Ok(())
}

fn disk(ssh: &Ssh, report: &mut Report, expected: &Expected) -> Result<()> {
    let device = if expected.encrypted {
        "/dev/mapper/cryptroot"
    } else {
        "/dev/vda2"
    };
    for (subvolume, mountpoint) in [
        ("@", "/"),
        ("@home", "/home"),
        ("@log", "/var/log"),
        ("@pkg", "/var/cache/pacman/pkg"),
        ("@.snapshots", "/.snapshots"),
    ] {
        let mount = ssh.run(&format!("findmnt -no SOURCE,OPTIONS {mountpoint}"))?;
        let holds = mount.text.starts_with(&format!("{device}[/{subvolume}] "))
            && mount.text.contains("compress=zstd:3");
        report.check(
            &format!("{mountpoint} is subvolume {subvolume}, compressed"),
            holds,
            &mount.text,
        );
    }
    let swap = ssh.run("swapon --show=NAME --noheadings")?;
    report.equals("swap is on zram", &swap.text, "/dev/zram0");
    let cmdline = ssh.run("cat /proc/cmdline")?;
    report.check(
        "the passphrase prompt waits as long as it takes, only where there is one",
        cmdline.text.contains("x-systemd.device-timeout=0") == expected.encrypted,
        &cmdline.text,
    );
    Ok(())
}

fn boot(ssh: &Ssh, report: &mut Report, expected: &Expected) -> Result<()> {
    let status = ssh.run("bootctl status 2>/dev/null | grep 'Secure Boot:'")?;
    let wanted = if expected.secure_boot {
        "enabled (user)"
    } else {
        "disabled"
    };
    report.contains("Secure Boot state", &status.text, wanted);
    if expected.secure_boot {
        let verify = ssh.sudo("sbctl verify 2>&1")?;
        report.check(
            "everything on the EFI partition is signed",
            unsigned(&verify.text).is_some_and(|files| files.is_empty()),
            &verify.text,
        );
    }
    Ok(())
}

fn software(ssh: &Ssh, report: &mut Report, expected: &Expected) -> Result<()> {
    let rust = ssh.run(
        "rm -rf /tmp/e2e && cargo new -q /tmp/e2e && cd /tmp/e2e && cargo run -q && \
         rustup show active-toolchain && cargo clippy --version && rustc --print sysroot",
    )?;
    report.contains(
        "cargo builds and runs a program",
        &rust.text,
        "Hello, world!",
    );
    report.contains(
        "the stable toolchain is active",
        &rust.text,
        "stable-x86_64",
    );
    report.contains("clippy is there", &rust.text, "clippy ");
    report.contains(
        "the toolchain belongs to the user",
        &rust.text,
        &format!("/home/{USER}/.rustup/toolchains"),
    );
    let tools = ssh.run(
        "paru --version && sccache --version && cargo nextest --version && git --version && \
         grep sccache ~/.cargo/config.toml",
    )?;
    report.check(
        "development tools are there exactly when asked for",
        (tools.status == 0) == expected.dev_tools,
        &tools.text,
    );
    let desktop = ssh.run("pacman -Qq hyprland greetd pipewire")?;
    report.check(
        "the desktop is there exactly when asked for",
        (desktop.status == 0) == expected.desktop,
        &desktop.text,
    );
    if expected.online {
        let databases = ssh.run("ls /var/lib/pacman/sync")?;
        report.contains(
            "the package databases are there",
            &databases.text,
            "extra.db",
        );
    }
    Ok(())
}

fn log(ssh: &Ssh, report: &mut Report) -> Result<()> {
    let found = ssh.sudo(&format!(
        "test -s /var/log/crucible.log && \
         ! grep -E -e '{PASSWORD}' -e '{PASSPHRASE}' -e '\\$6\\$' /var/log/crucible.log"
    ))?;
    report.check(
        "the installation log is kept and holds no password",
        found.status == 0,
        &found.text,
    );
    Ok(())
}

pub(super) fn check(ssh: &Ssh, report: &mut Report, expected: &Expected) -> Result<()> {
    report.step("checking the installed system");
    system(ssh, report, expected)?;
    disk(ssh, report, expected)?;
    boot(ssh, report, expected)?;
    software(ssh, report, expected)?;
    log(ssh, report)
}
