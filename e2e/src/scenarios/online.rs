//! Installing the latest packages from the mirrors.

use super::installed::{self, Expected};
use super::{Bench, minutes};
use crate::report::Report;
use crucible::config::{Profile, Shell, Source};
use quench_core::{Result, bail};

pub(super) fn run(bench: &mut Bench, report: &mut Report) -> Result<()> {
    report.step("booting the stick, with a network");
    bench.boot_stick(true)?;
    let reached = bench.live(
        "for i in $(seq 60); do curl -fsI https://geo.mirror.pkgbuild.com/ >/dev/null && exit 0; sleep 2; done; exit 1",
        minutes(5),
    )?;
    report.check(
        "the live system reaches a mirror",
        reached.status == 0,
        &reached.text,
    );

    let mut config = bench.config()?;
    config.packages.source = Source::Online;
    config.packages.profile = Profile::Minimal;
    config.user.shell = Shell::Zsh;
    bench.upload("/root/online.toml", &config)?;
    if !bench.install("/root/online.toml", report)? {
        bail!("nothing to boot");
    }
    let ssh = bench.boot_disk(None, report)?;
    installed::check(
        &ssh,
        report,
        &Expected {
            dev_tools: true,
            online: true,
            shell: "zsh",
            ..Expected::default()
        },
    )
}
