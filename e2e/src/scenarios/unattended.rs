//! Installing from a configuration file: first everything that must be refused without touching
//! the disk, then a small encrypted system that is unlocked slowly.

use super::installed::{self, Expected};
use super::{Bench, PASSPHRASE, minutes};
use crate::report::Report;
use crucible::config::{Config, Profile};
use quench_core::{Result, bail};
use std::time::Duration;

/// Longer than the 90 seconds systemd waits for a device by default.
const SLOW: Duration = Duration::from_secs(110);

fn untouched(bench: &mut Bench, report: &mut Report, after: &str) -> Result<()> {
    let signatures = bench.live_ok("wipefs --no-act /dev/vda", minutes(1))?;
    report.check(
        &format!("the disk is untouched after {after}"),
        signatures.trim().is_empty(),
        &signatures,
    );
    Ok(())
}

/// An installation that must fail, with `why` in what it says.
fn refused(
    bench: &mut Bench,
    report: &mut Report,
    what: &str,
    command: &str,
    why: &str,
) -> Result<()> {
    let output = bench.live(command, minutes(5))?;
    let detail = format!("status {}:\n{}", output.status, output.text);
    report.check(
        what,
        output.status != 0 && output.text.contains(why),
        &detail,
    );
    Ok(())
}

fn refusals(bench: &mut Bench, report: &mut Report, good: &Config) -> Result<()> {
    let mut stick = good.clone();
    stick.disk.device = Some("/dev/sda".into());
    bench.upload("/root/stick.toml", &stick)?;
    refused(
        bench,
        report,
        "installing on the stick is refused",
        "crucible install --config /root/stick.toml --yes",
        "cannot be used",
    )?;

    refused(
        bench,
        report,
        "nothing happens without the disk's name",
        "echo no | crucible install --config /root/good.toml",
        "not confirmed",
    )?;
    untouched(bench, report, "no confirmation")?;

    let mut missing = good.clone();
    missing.packages.extra = vec!["no-such-package-e2e".into()];
    bench.upload("/root/missing.toml", &missing)?;
    refused(
        bench,
        report,
        "a package the stick lacks stops the installation",
        "crucible install --config /root/missing.toml --yes",
        "no-such-package-e2e",
    )?;
    untouched(bench, report, "a missing package")
}

pub(super) fn run(bench: &mut Bench, report: &mut Report) -> Result<()> {
    report.step("booting the stick, offline");
    bench.boot_stick(false)?;

    let mut config = bench.config()?;
    config.system.locale = "pl_PL.UTF-8".into();
    config.system.keymap = "pl".into();
    config.disk.encrypt = true;
    config.disk.passphrase_file = Some("/root/passphrase".into());
    config.packages.profile = Profile::Minimal;
    config.packages.dev_tools = false;
    bench.live_ok(&format!("echo {PASSPHRASE} >/root/passphrase"), minutes(1))?;
    bench.upload("/root/good.toml", &config)?;

    refusals(bench, report, &config)?;
    if !bench.install("/root/good.toml", report)? {
        bail!("nothing to boot");
    }
    let ssh = bench.boot_disk(Some(SLOW), report)?;
    report.check("a passphrase typed late still unlocks", true, "");
    installed::check(
        &ssh,
        report,
        &Expected {
            encrypted: true,
            locale: "pl_PL.UTF-8",
            keymap: "pl",
            ..Expected::default()
        },
    )
}
