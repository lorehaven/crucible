use crate::support::{HASH, PASSPHRASE, config, facts, ids, plan, secrets};
use crucible::config::{Config, Profile, Shell, Source};
use crucible::facts::{Facts, GpuVendor};
use crucible::packages::{everything, selection};
use crucible::plan::{Action, Plan, Secrets, TARGET, partition};
use std::fmt::Write as _;

/// The plan as `crucible plan` prints it.
fn text(plan: &Plan) -> String {
    let mut text = String::new();
    for step in &plan.steps {
        let _ = writeln!(text, "# {}", step.title);
        for action in &step.actions {
            let _ = writeln!(text, "{action}");
            if let Action::Write { contents, .. } = action {
                text += contents;
            }
        }
    }
    text
}

fn full() -> (Config, Facts) {
    let mut config = config();
    config.disk.encrypt = true;
    config.disk.tpm2 = true;
    config.boot.secure_boot = true;
    config.user.shell = Shell::Fish;
    config.packages.profile = Profile::Desktop;
    config.system.ssh = true;
    let mut facts = facts();
    facts.tpm2 = true;
    facts.setup_mode = true;
    (config, facts)
}

fn position(text: &str, needle: &str) -> usize {
    text.find(needle)
        .unwrap_or_else(|| panic!("'{needle}' is not in the plan:\n{text}"))
}

#[quench_test::test]
fn partitions_are_named_after_the_kind_of_disk() {
    assert_eq!(partition("/dev/sda", 1), "/dev/sda1");
    assert_eq!(partition("/dev/nvme0n1", 2), "/dev/nvme0n1p2");
    assert_eq!(partition("/dev/mmcblk0", 2), "/dev/mmcblk0p2");
}

#[quench_test::test]
fn nothing_is_erased_before_the_packages_are_known_to_resolve() {
    let (config, facts) = full();
    let text = text(&plan(&config, &facts));
    assert!(position(&text, "pacman -Sp") < position(&text, "wipefs"));
}

#[quench_test::test]
fn the_boot_configuration_is_in_place_before_the_packages() {
    // So that the initramfs is built once, and right.
    let (config, facts) = full();
    let text = text(&plan(&config, &facts));
    let pacstrap = position(&text, "pacstrap");
    for file in [
        "/etc/vconsole.conf",
        "/etc/mkinitcpio.conf.d/crucible.conf",
        "/etc/mkinitcpio.d/linux.preset",
        "/etc/kernel/cmdline",
    ] {
        assert!(
            position(&text, &format!("write {TARGET}{file}")) < pacstrap,
            "{file}"
        );
    }
}

#[quench_test::test]
fn passwords_never_show() {
    let (config, facts) = full();
    let plan = plan(&config, &facts);
    let shown = text(&plan);
    let debugged = format!("{plan:?}{:?}", secrets());
    assert!(!shown.contains(PASSPHRASE) && !shown.contains(HASH));
    assert!(!debugged.contains(PASSPHRASE));
    // They reach the programs through standard input only.
    let in_arguments = plan.steps.iter().flat_map(|s| &s.actions).any(|action| {
        matches!(action, Action::Run(cmd)
            if cmd.args.iter().any(|a| a.contains(PASSPHRASE) || a.contains(HASH)))
    });
    assert!(!in_arguments);
}

#[quench_test::test]
fn an_encrypted_secure_system() {
    let (config, facts) = full();
    let plan = plan(&config, &facts);
    let text = text(&plan);
    position(&text, "cryptsetup luksFormat --type luks2");
    position(
        &text,
        "mkfs.btrfs --force --label arch --uuid 11111111-2222-3333-4444-555555555555 /dev/mapper/cryptroot",
    );
    position(
        &text,
        "rd.luks.name=aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee=cryptroot rd.luks.options=aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee=tpm2-device=auto root=UUID=11111111-2222-3333-4444-555555555555 rootflags=subvol=@,x-systemd.device-timeout=0 rw zswap.enabled=0",
    );
    position(&text, "block sd-encrypt filesystems");
    position(&text, "UUID=1234-ABCD /boot vfat");
    position(
        &text,
        "UUID=11111111-2222-3333-4444-555555555555 /.snapshots btrfs noatime,compress=zstd:3,subvol=@.snapshots 0 0",
    );
    position(&text, "sbctl enroll-keys --microsoft");
    position(&text, "/usr/local/bin/crucible-tpm-enroll");
    position(&text, "sshd.service greetd.service");
    position(&text, "start-hyprland");
    assert!(position(&text, "sbctl create-keys") < position(&text, "bootctl --esp-path=/boot"));
    assert!(plan.notes.iter().any(|n| n.contains("crucible-tpm-enroll")));
}

#[quench_test::test]
fn keys_are_not_enrolled_outside_setup_mode() {
    let (config, mut facts) = full();
    facts.setup_mode = false;
    let plan = plan(&config, &facts);
    assert!(!text(&plan).contains("enroll-keys"));
    assert!(plan.notes.iter().any(|n| n.contains("Setup Mode")));
}

#[quench_test::test]
fn a_plain_system_has_none_of_it() {
    let text = text(&plan(&config(), &facts()));
    for absent in [
        "cryptsetup luksFormat",
        "sbctl",
        "greetd",
        "sd-encrypt",
        "rd.luks",
    ] {
        assert!(!text.contains(absent), "{absent}");
    }
    position(
        &text,
        "mkfs.btrfs --force --label arch --uuid 11111111-2222-3333-4444-555555555555 /dev/nvme0n1p2",
    );
    position(&text, "rootflags=subvol=@ rw");
}

#[quench_test::test]
fn offline_packages_come_from_the_stick_without_copies() {
    let text = text(&plan(&config(), &facts()));
    position(&text, "CacheDir = /run/archiso/bootmnt/crucible/repo");
    position(&text, "Server = file:///run/archiso/bootmnt/crucible/repo");
    position(
        &text,
        &format!("pacstrap -C /run/crucible/pacman.conf -c {TARGET}"),
    );
    assert!(!text.contains("mirrorlist"));
    assert!(!text.contains("rustup update"));
}

#[quench_test::test]
fn online_packages_come_from_the_mirrors_into_the_new_system() {
    let mut config = config();
    config.packages.source = Source::Online;
    let text = text(&plan(&config, &facts()));
    position(&text, "[core]\nInclude = /etc/pacman.d/mirrorlist");
    // Caching on the live system would fill its memory.
    position(
        &text,
        &format!("pacstrap -C /run/crucible/pacman.conf {TARGET}"),
    );
    position(&text, "rustup update stable");
    assert!(!text.contains("[crucible]"));
}

#[quench_test::test]
fn rust_comes_from_the_stick_or_the_network() {
    let with = text(&plan(&config(), &facts()));
    position(
        &with,
        &format!("/opt/crucible/rustup {TARGET}/home/ada/.rustup"),
    );
    assert!(!with.contains("rustup default"));
    // The live system's own toolchain location must not leak into the new system.
    position(
        &with,
        "env --unset=RUSTUP_HOME --unset=CARGO_HOME HOME=/home/ada rustc",
    );
    // The copy happens before the ownership is handed to the user.
    assert!(position(&with, ".rustup\n") < position(&with, "chown --recursive ada:ada"));

    let mut bare = facts();
    bare.rust_bundle = None;
    position(&text(&plan(&config(), &bare)), "rustup default stable");
}

#[quench_test::test]
fn missing_passwords_stop_the_plan() {
    let (config, facts) = full();
    let problems = crucible::plan::plan(&config, &facts, &Secrets::default(), &ids()).unwrap_err();
    assert_eq!(
        problems,
        ["no user password is set", "no disk passphrase is set"]
    );
}

#[quench_test::test]
fn the_selection_follows_the_choices() {
    let (config, mut facts) = full();
    facts.gpus = vec![GpuVendor::Nvidia];
    let packages = selection(&config, &facts);
    for wanted in [
        "amd-ucode",
        "cryptsetup",
        "tpm2-tss",
        "sbctl",
        "openssh",
        "fish",
        "hyprland",
        "nvidia-open",
        "paru",
        "rustup",
        "gcc",
        "sccache",
    ] {
        assert!(packages.iter().any(|p| p == wanted), "{wanted}");
    }
    assert!(
        !packages
            .iter()
            .any(|p| p == "vulkan-radeon" || p == "intel-ucode")
    );

    facts.bundle.aur = None;
    assert!(!selection(&config, &facts).iter().any(|p| p == "paru"));
}

#[quench_test::test]
fn the_stick_carries_everything_any_selection_can_ask_for() {
    let all = everything(&["htop".into()]);
    let mut facts = facts();
    for gpu in [
        GpuVendor::Amd,
        GpuVendor::Intel,
        GpuVendor::Nvidia,
        GpuVendor::Virtual,
    ] {
        for shell in Shell::ALL {
            let (mut config, _) = full();
            config.user.shell = shell;
            facts.gpus = vec![gpu];
            for package in selection(&config, &facts) {
                assert!(package == "paru" || all.contains(&package), "{package}");
            }
        }
    }
    assert!(all.iter().any(|p| p == "htop"));
    assert!(!all.iter().any(|p| p == "paru"));
}
