//! A made-up machine and configuration the tests share.

use crucible::config::Config;
use crucible::facts::{Bundle, Cpu, DiskInfo, Facts, GpuVendor};
use crucible::plan::{Ids, Plan, Secrets};
use crucible::secret::Secret;

pub const HASH: &str = "$6$salt$0123456789abcdef";
pub const PASSPHRASE: &str = "correct horse battery staple";

pub fn disk(name: &str, gib: u64) -> DiskInfo {
    DiskInfo {
        path: format!("/dev/{name}"),
        name: name.into(),
        size: gib * 1024 * 1024 * 1024,
        model: "Test Disk".into(),
        transport: "nvme".into(),
        unusable: None,
    }
}

pub fn facts() -> Facts {
    Facts {
        uefi: true,
        cpu: Cpu::Amd,
        ram_mib: 32 * 1024,
        gpus: vec![GpuVendor::Amd],
        disks: vec![disk("nvme0n1", 500), disk("sda", 8)],
        bundle: Bundle {
            repo: Some("/run/archiso/bootmnt/crucible/repo".into()),
            aur: Some("/run/archiso/bootmnt/crucible/aur".into()),
        },
        rust_bundle: Some("/opt/crucible/rustup".into()),
        timezones: vec!["Europe/Warsaw".into(), "UTC".into()],
        locales: vec!["en_US.UTF-8".into(), "pl_PL.UTF-8".into()],
        keymaps: vec!["pl".into(), "us".into()],
        ..Facts::default()
    }
}

pub fn config() -> Config {
    let mut config = Config::default();
    config.disk.device = Some("/dev/nvme0n1".into());
    config.user.name = "ada".into();
    config
}

pub fn ids() -> Ids {
    Ids {
        esp: "1234ABCD".into(),
        root: "11111111-2222-3333-4444-555555555555".into(),
        luks: "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into(),
    }
}

pub fn secrets() -> Secrets {
    Secrets {
        password_hash: Some(HASH.into()),
        passphrase: Some(Secret::new(PASSPHRASE)),
    }
}

pub fn plan(config: &Config, facts: &Facts) -> Plan {
    crucible::plan::plan(config, facts, &secrets(), &ids()).expect("a valid plan")
}
