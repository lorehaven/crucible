//! Booting: unified kernel images built by mkinitcpio, started by systemd-boot, optionally signed
//! for Secure Boot with the machine's own keys.

use super::{Action, Cmd, Context, MAPPER, Step, TARGET, run, target_file};

const UKIS: [&str; 2] = [
    "/boot/EFI/Linux/arch-linux.efi",
    "/boot/EFI/Linux/arch-linux-fallback.efi",
];
const LOADER_SOURCE: &str = "/usr/lib/systemd/boot/efi/systemd-bootx64.efi";

const PRESET: &str = r#"# mkinitcpio preset for the 'linux' package: unified kernel images.
ALL_kver="/boot/vmlinuz-linux"

PRESETS=('default' 'fallback')

default_uki="/boot/EFI/Linux/arch-linux.efi"

fallback_uki="/boot/EFI/Linux/arch-linux-fallback.efi"
fallback_options="-S autodetect"
"#;

fn hooks(context: &Context) -> String {
    let encrypt = if context.config.disk.encrypt {
        " sd-encrypt"
    } else {
        ""
    };
    format!(
        "HOOKS=(base systemd autodetect microcode modconf kms keyboard sd-vconsole block{encrypt} filesystems fsck)\n"
    )
}

#[must_use]
pub(super) fn cmdline(context: &Context) -> String {
    let config = context.config;
    let ids = context.ids;
    let mut params = Vec::new();
    if config.disk.encrypt {
        params.push(format!("rd.luks.name={}={MAPPER}", ids.luks));
        if config.disk.tpm2 {
            // Falls back to the passphrase while nothing is enrolled.
            params.push(format!("rd.luks.options={}=tpm2-device=auto", ids.luks));
        }
    }
    params.push(format!("root=UUID={}", ids.root));
    let mut root_flags = String::from("rootflags=subvol=@");
    if config.disk.encrypt {
        // Waiting for the passphrase may take any time; systemd would give up after 90 seconds
        // and leave an emergency shell that the locked root account cannot use.
        root_flags.push_str(",x-systemd.device-timeout=0");
    }
    params.push(root_flags);
    params.push("rw".into());
    if config.disk.zram {
        params.push("zswap.enabled=0".into());
    }
    params.extend(config.boot.kernel_params.iter().cloned());
    params.join(" ") + "\n"
}

/// Written before the packages are installed, so the first initramfs build is already the final one.
pub(super) fn prepare_step(context: &Context) -> Step {
    Step::new(
        "Prepare the boot configuration",
        1,
        vec![
            target_file(
                "/etc/vconsole.conf",
                format!("KEYMAP={}\n", context.config.system.keymap),
            ),
            target_file("/etc/mkinitcpio.conf.d/crucible.conf", hooks(context)),
            target_file("/etc/mkinitcpio.d/linux.preset", PRESET),
            target_file("/etc/kernel/cmdline", cmdline(context)),
            run(Cmd::new(
                "mkdir",
                ["--parents", &format!("{TARGET}/boot/EFI/Linux")],
            )),
        ],
    )
}

fn sign(path: &str) -> Action {
    run(Cmd::chroot("sbctl", ["sign", "--save", path]))
}

pub(super) fn loader_step(context: &Context) -> Step {
    let secure = context.config.boot.secure_boot;
    // pacman reports a failed initramfs build only as a warning.
    let mut actions: Vec<Action> = UKIS
        .iter()
        .map(|uki| run(Cmd::new("test", ["-s", &format!("{TARGET}{uki}")])))
        .collect();
    if secure {
        actions.push(run(Cmd::chroot("sbctl", ["create-keys"])));
        if context.facts.setup_mode {
            // Microsoft's keys stay: many graphics cards need them for their firmware.
            actions.push(run(Cmd::chroot("sbctl", ["enroll-keys", "--microsoft"])));
        }
        // `bootctl` prefers the `.signed` file, and pacman hooks re-sign it on updates.
        actions.push(run(Cmd::chroot(
            "sbctl",
            [
                "sign",
                "--save",
                "--output",
                &format!("{LOADER_SOURCE}.signed"),
                LOADER_SOURCE,
            ],
        )));
    }
    actions.push(run(Cmd::chroot(
        "bootctl",
        ["--esp-path=/boot", "--variables=yes", "install"],
    )));
    actions.push(target_file(
        "/boot/loader/loader.conf",
        "default arch-linux.efi\ntimeout 3\nconsole-mode keep\neditor no\n",
    ));
    if secure {
        actions.extend(UKIS.iter().map(|uki| sign(uki)));
    }
    if context.config.disk.tpm2 {
        let script = format!(
            "#!/bin/sh\n\
             # Lets the TPM unlock the root disk while Secure Boot stays as it is now (PCR 7).\n\
             exec systemd-cryptenroll --wipe-slot=tpm2 --tpm2-device=auto --tpm2-pcrs=7 \\\n    \
             /dev/disk/by-uuid/{}\n",
            context.ids.luks
        );
        actions.push(Action::Write {
            path: format!("{TARGET}/usr/local/bin/crucible-tpm-enroll"),
            contents: script,
            mode: 0o755,
        });
    }
    Step::new("Install the boot loader", 4, actions)
}
