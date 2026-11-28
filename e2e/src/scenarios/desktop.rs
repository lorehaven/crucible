//! The way most people install: boot the stick, set things on the screens, press Install.

use super::installed::{self, Expected};
use super::{Bench, PASSPHRASE, PASSWORD, USER, minutes};
use crate::report::Report;
use crate::ssh::Ssh;
use quench_core::{Result, bail};
use std::thread;
use std::time::{Duration, Instant};

/// The line of the installer's screen that is selected.
#[must_use]
pub fn selected(screen: &str) -> Option<&str> {
    screen
        .lines()
        .find_map(|line| line.strip_prefix("> "))
        .map(str::trim_end)
}

/// The value shown for a menu line, whether it is selected or not.
#[must_use]
pub fn value<'a>(screen: &'a str, item: &str) -> Option<&'a str> {
    screen.lines().find_map(|line| {
        let line = line
            .strip_prefix("> ")
            .or_else(|| line.strip_prefix("  "))?;
        line.strip_prefix(item)?.strip_prefix("  ").map(str::trim)
    })
}

fn key(bench: &mut Bench, key: &str) -> Result<()> {
    bench.machine()?.press(&[key])
}

fn text(bench: &mut Bench, text: &str) -> Result<()> {
    bench.machine()?.type_text(text)
}

/// Moves to a line of the menu and presses Enter.
fn open(bench: &mut Bench, item: &str) -> Result<()> {
    bench.wait_screen("the menu", Duration::from_secs(10), |screen| {
        screen.contains("q quit")
    })?;
    for _ in 0..30 {
        let screen = bench.screen()?;
        if selected(&screen).is_some_and(|line| line.starts_with(item)) {
            return key(bench, "ret");
        }
        key(bench, "down")?;
        thread::sleep(Duration::from_millis(100));
    }
    bail!("there is no menu line '{item}'")
}

/// Picks from the list a menu line opens, by typing part of the entry.
fn choose(bench: &mut Bench, item: &str, filter: &str) -> Result<()> {
    open(bench, item)?;
    bench.wait_screen("the list", Duration::from_secs(10), |screen| {
        screen.contains("type to filter")
    })?;
    text(bench, filter)?;
    bench.wait_screen("the filtered list", Duration::from_secs(10), |screen| {
        selected(screen).is_some_and(|line| line.contains(filter))
    })?;
    key(bench, "ret")
}

/// Types into the field a menu line opens, once per entry of `entries`.
fn fill(bench: &mut Bench, item: &str, entries: &[&str]) -> Result<()> {
    open(bench, item)?;
    bench.wait_screen("the field", Duration::from_secs(10), |screen| {
        screen.contains("Enter accept")
    })?;
    type_entries(bench, entries)
}

fn type_entries(bench: &mut Bench, entries: &[&str]) -> Result<()> {
    for entry in entries {
        text(bench, &format!("{entry}\n"))?;
        thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

fn live_system(bench: &mut Bench, report: &mut Report) -> Result<()> {
    // Without a network the stock live system never makes its package keyring.
    let keyring = bench.live(
        "for i in $(seq 90); do systemctl is-active -q pacman-init && exit 0; sleep 1; done; \
         systemctl status pacman-init --no-pager",
        minutes(3),
    )?;
    report.check(
        "the package keyring is ready without a network",
        keyring.status == 0,
        &keyring.text,
    );
    let probe = bench.live_ok("crucible probe", minutes(1))?;
    report.contains(
        "the stick's packages are found",
        &probe,
        "Package bundle: Some",
    );
    report.contains("the stick's paru is found", &probe, "AUR bundle: Some");
    report.contains("the firmware is in Setup Mode", &probe, "setup mode true");
    let stick = probe
        .lines()
        .find(|line| line.contains("(usb)"))
        .unwrap_or_default();
    report.check(
        "the stick cannot be installed on",
        stick.contains('['),
        &probe,
    );
    let rust = bench.live(
        "rm -rf /tmp/live && cargo new -q /tmp/live && cd /tmp/live && cargo run -q",
        minutes(3),
    )?;
    report.contains("Rust works on the live system", &rust.text, "Hello, world!");
    Ok(())
}

fn settings(bench: &mut Bench, report: &mut Report) -> Result<()> {
    let screen = bench.wait_screen("the installer", minutes(2), |screen| {
        screen.contains("Crucible - Arch Linux installer") && screen.contains("[ Install ]")
    })?;
    report.equals(
        "the stick's configuration is loaded",
        value(&screen, "Hostname").unwrap_or_default(),
        crate::stick::HOSTNAME,
    );
    report.contains(
        "packages come from the stick",
        value(&screen, "Packages").unwrap_or_default(),
        "offline",
    );

    open(bench, "Disk")?;
    let disks = bench.wait_screen("the disks", Duration::from_secs(10), |screen| {
        screen.contains("/dev/vda")
    })?;
    report.check(
        "the list shows why the stick is refused",
        disks
            .lines()
            .any(|l| l.contains("(usb)") && l.contains('[')),
        &disks,
    );
    text(bench, "vda")?;
    key(bench, "ret")?;

    // Turning encryption on asks for the passphrase at once.
    open(bench, "Encryption")?;
    bench.wait_screen("the passphrase", Duration::from_secs(10), |screen| {
        screen.contains("Enter accept")
    })?;
    type_entries(bench, &[PASSPHRASE, PASSPHRASE])?;
    open(bench, "Secure Boot")?;
    fill(bench, "User", &[USER])?;
    fill(bench, "Password", &[PASSWORD, PASSWORD])?;
    choose(bench, "Shell", "fish")?;

    let screen = bench.wait_screen("the filled menu", Duration::from_secs(10), |screen| {
        value(screen, "Shell") == Some("fish")
    })?;
    for (item, expected) in [
        ("Encryption", "LUKS2"),
        ("Passphrase", "set"),
        ("User", USER),
        ("Password", "set"),
    ] {
        report.equals(
            &format!("'{item}' is set"),
            value(&screen, item).unwrap_or_default(),
            expected,
        );
    }
    Ok(())
}

fn install(bench: &mut Bench, report: &mut Report) -> Result<()> {
    open(bench, "[ Install ]")?;
    bench.wait_screen("the review", Duration::from_secs(10), |screen| {
        screen.contains("will be erased")
    })?;
    text(bench, "sda\n")?;
    let refused = bench.wait_screen("the refusal", Duration::from_secs(10), |screen| {
        screen.contains("not the name of the disk")
    });
    report.check(
        "another disk's name does not confirm",
        refused.is_ok(),
        "no refusal appeared",
    );
    for _ in 0..3 {
        key(bench, "backspace")?;
    }
    bench.machine()?.screenshot("review")?;
    report.step("installing");
    let started = Instant::now();
    text(bench, "vda\n")?;
    let screen = bench.wait_screen("the end of the installation", minutes(20), |screen| {
        screen.contains("Installed. Remove the stick") || screen.contains("installation failed")
    })?;
    bench.machine()?.screenshot("installed")?;
    if !report.check(
        "the installation succeeds",
        screen.contains("Installed. Remove the stick"),
        &screen,
    ) {
        bail!("nothing to boot");
    }
    report.note(format!(
        "installed in {}",
        crucible::exec::elapsed(started.elapsed())
    ));
    key(bench, "r")?;
    bench.machine()?.wait_exit(minutes(3))?;
    report.check("'r' reboots the machine", true, "");
    Ok(())
}

/// Logs in on the greeter and waits for the desktop.
fn log_in(bench: &mut Bench, ssh: &Ssh, report: &mut Report) -> Result<()> {
    report.step("logging in to the desktop");
    let wait = |script: &str| -> Result<bool> {
        let started = Instant::now();
        while started.elapsed() < minutes(2) {
            if ssh.sudo(script)?.status == 0 {
                return Ok(true);
            }
            thread::sleep(Duration::from_secs(2));
        }
        Ok(false)
    };
    let greeter = wait("grep -aq 'Username' /dev/vcs1")?;
    if !report.check("the login screen appears", greeter, "no greeter on tty1") {
        return Ok(());
    }
    text(bench, &format!("{USER}\n"))?;
    thread::sleep(Duration::from_secs(2));
    text(bench, &format!("{PASSWORD}\n"))?;
    let desktop = wait(&format!("pgrep -u {USER} -x Hyprland"))?;
    // The compositor needs a moment to draw.
    thread::sleep(Duration::from_secs(8));
    bench.machine()?.screenshot("desktop")?;
    report.check(
        "Hyprland starts for the user",
        desktop,
        "no Hyprland process appeared",
    );
    let sound = ssh.run("systemctl --user is-active pipewire.socket")?;
    report.equals("PipeWire is ready", &sound.text, "active");
    Ok(())
}

pub(super) fn run(bench: &mut Bench, report: &mut Report) -> Result<()> {
    report.step("booting the stick, offline");
    bench.boot_stick(false)?;
    live_system(bench, report)?;
    settings(bench, report)?;
    install(bench, report)?;
    let ssh = bench.boot_disk(Some(Duration::ZERO), report)?;
    installed::check(
        &ssh,
        report,
        &Expected {
            encrypted: true,
            secure_boot: true,
            desktop: true,
            dev_tools: true,
            shell: "fish",
            ..Expected::default()
        },
    )?;
    log_in(bench, &ssh, report)
}
