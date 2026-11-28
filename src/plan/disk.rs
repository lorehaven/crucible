//! Partitions, encryption and filesystems: GPT with an EFI system partition and one btrfs root.

use super::{Action, Cmd, Context, MAPPER, Step, TARGET, partition, run};
use crate::secret::Secret;

/// Subvolumes and where they are mounted. `@` is the root itself.
pub const SUBVOLUMES: [(&str, &str); 5] = [
    ("@", "/"),
    ("@home", "/home"),
    ("@log", "/var/log"),
    ("@pkg", "/var/cache/pacman/pkg"),
    ("@.snapshots", "/.snapshots"),
];
pub const BTRFS_OPTIONS: &str = "noatime,compress=zstd:3";
/// FAT has no permissions; the random seed of the boot loader must not be world-readable.
pub const ESP_OPTIONS: &str = "fmask=0077,dmask=0077";

/// The GPT type of the x86-64 root partition.
const ROOT_TYPE: &str = "4f68bce3-e8cd-4db1-96e7-fbcaf984b709";

fn settle() -> Action {
    run(Cmd::new("udevadm", ["settle"]))
}

pub(super) fn partition_step(device: &str) -> Step {
    let table =
        format!("label: gpt\nsize=1GiB, type=U, name=\"ESP\"\ntype={ROOT_TYPE}, name=\"root\"\n");
    Step::new(
        "Partition the disk",
        2,
        vec![
            run(Cmd::new("wipefs", ["--all", "--force", device])),
            run(Cmd::new(
                "sfdisk",
                ["--wipe", "always", "--wipe-partitions", "always", device],
            )
            .input(table)),
            settle(),
        ],
    )
}

pub(super) fn encrypt_step(context: &Context, device: &str, passphrase: &Secret) -> Step {
    let part = partition(device, 2);
    Step::new(
        "Encrypt the root partition",
        5,
        vec![
            run(Cmd::new(
                "cryptsetup",
                [
                    "luksFormat",
                    "--type",
                    "luks2",
                    "--batch-mode",
                    "--uuid",
                    &context.ids.luks,
                    "--key-file",
                    "-",
                    &part,
                ],
            )
            .input(passphrase.expose())),
            run(Cmd::new(
                "cryptsetup",
                [
                    "open",
                    "--allow-discards",
                    "--persistent",
                    "--key-file",
                    "-",
                    &part,
                    MAPPER,
                ],
            )
            .input(passphrase.expose())),
            settle(),
        ],
    )
}

/// The block device that holds the root filesystem.
pub(super) fn root_device(context: &Context, device: &str) -> String {
    if context.config.disk.encrypt {
        format!("/dev/mapper/{MAPPER}")
    } else {
        partition(device, 2)
    }
}

pub(super) fn filesystems_step(context: &Context, device: &str) -> Step {
    let esp = partition(device, 1);
    let root = root_device(context, device);
    let mut actions = vec![
        run(Cmd::new(
            "mkfs.fat",
            ["-F", "32", "-n", "ESP", "-i", &context.ids.esp, &esp],
        )),
        run(Cmd::new(
            "mkfs.btrfs",
            [
                "--force",
                "--label",
                "arch",
                "--uuid",
                &context.ids.root,
                &root,
            ],
        )),
        settle(),
        run(Cmd::new("mount", ["--mkdir", &root, TARGET])),
    ];
    for (name, _) in SUBVOLUMES {
        actions.push(run(Cmd::new(
            "btrfs",
            ["subvolume", "create", &format!("{TARGET}/{name}")],
        )));
    }
    actions.push(run(Cmd::new("umount", [TARGET])));
    for (name, mountpoint) in SUBVOLUMES {
        let at = format!("{TARGET}{}", mountpoint.trim_end_matches('/'));
        let options = format!("{BTRFS_OPTIONS},subvol={name}");
        actions.push(run(Cmd::new(
            "mount",
            ["--mkdir", "--options", &options, &root, &at],
        )));
    }
    actions.push(run(Cmd::new(
        "mount",
        [
            "--mkdir",
            "--options",
            ESP_OPTIONS,
            &esp,
            &format!("{TARGET}/boot"),
        ],
    )));
    Step::new("Create the filesystems", 3, actions)
}

/// Leaves the disk unmounted and closed.
pub(super) fn teardown(encrypted: bool) -> Vec<Cmd> {
    let mut commands = vec![Cmd::new("umount", ["--recursive", TARGET]).optional()];
    if encrypted {
        commands.push(Cmd::new("cryptsetup", ["close", MAPPER]).optional());
    }
    commands
}
