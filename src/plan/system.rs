//! The packages and everything configured inside the new system.

use super::disk::{BTRFS_OPTIONS, ESP_OPTIONS, SUBVOLUMES};
use super::{Action, Cmd, Context, LOG, Step, TARGET, WORK, run, target_file, write};
use crate::config::{Profile, Shell};
use std::fmt::Write as _;

fn pacman_conf_path() -> String {
    format!("{WORK}/pacman.conf")
}

/// The pacman configuration used to install: the stick's repositories, or the mirrors.
fn pacman_conf(context: &Context) -> String {
    let bundle = &context.facts.bundle;
    let mut conf = String::from(
        "[options]\n\
         Architecture = auto\n\
         SigLevel = Required DatabaseOptional\n\
         LocalFileSigLevel = Optional\n\
         ParallelDownloads = 10\n",
    );
    if context.offline {
        // Packages are used where they are, without a copy into a cache first.
        for dir in [&bundle.repo, &bundle.aur].into_iter().flatten() {
            let _ = writeln!(conf, "CacheDir = {}", dir.display());
        }
        conf.push_str("CacheDir = /var/cache/pacman/pkg\n");
        if let Some(repo) = &bundle.repo {
            let _ = writeln!(conf, "\n[crucible]\nServer = file://{}", repo.display());
        }
    } else {
        for name in ["core", "extra"] {
            let _ = writeln!(conf, "\n[{name}]\nInclude = /etc/pacman.d/mirrorlist");
        }
    }
    if let Some(aur) = &bundle.aur {
        // Built on this stick, so there is no signature to check.
        let _ = writeln!(
            conf,
            "\n[crucible-aur]\nSigLevel = Optional TrustAll\nServer = file://{}",
            aur.display()
        );
    }
    conf
}

/// Everything that can fail for a reason found without touching the disk.
pub(super) fn preflight(context: &Context) -> Step {
    let conf = pacman_conf_path();
    let db = format!("{WORK}/db");
    // What an earlier, failed attempt may have left behind.
    let mut actions: Vec<Action> = super::disk::teardown(true)
        .into_iter()
        .map(|cmd| run(cmd.ignoring_failure()))
        .collect();
    actions.extend([
        // The live system makes its pacman keyring at boot.
        run(Cmd::new("systemctl", ["start", "pacman-init.service"]).optional()),
        write(&conf, pacman_conf(context)),
        run(Cmd::new("mkdir", ["--parents", &db])),
        run(Cmd::new(
            "pacman",
            ["-Sy", "--noconfirm", "--config", &conf, "--dbpath", &db],
        )),
    ]);
    // Resolves every package and dependency without downloading anything.
    let mut resolve: Vec<String> = [
        "-Sp",
        "--noconfirm",
        "--config",
        &conf,
        "--dbpath",
        &db,
        "--print-format",
        "%n %v",
    ]
    .map(String::from)
    .to_vec();
    resolve.extend(context.packages.iter().cloned());
    actions.push(run(Cmd::new("pacman", resolve)));
    Step::new("Check the packages", 3, actions)
}

pub(super) fn packages_step(context: &Context) -> Step {
    let mut args: Vec<String> = vec!["-C".into(), pacman_conf_path()];
    if context.offline {
        // The cache directories of the configuration, which include the stick.
        args.push("-c".into());
    }
    args.push(TARGET.into());
    args.extend(context.packages.iter().cloned());
    Step::new(
        "Install the packages",
        60,
        vec![run(Cmd::new("pacstrap", args))],
    )
}

/// `/etc/fstab`, written from the identifiers the filesystems were made with.
#[must_use]
pub(super) fn fstab(context: &Context) -> String {
    let ids = context.ids;
    let mut table = String::from("# <device> <dir> <type> <options> <dump> <pass>\n");
    for (name, mountpoint) in SUBVOLUMES {
        let _ = writeln!(
            table,
            "UUID={} {mountpoint} btrfs {BTRFS_OPTIONS},subvol={name} 0 0",
            ids.root
        );
    }
    let _ = writeln!(
        table,
        "UUID={} /boot vfat noatime,{ESP_OPTIONS} 0 2",
        ids.esp_uuid()
    );
    table
}

pub(super) fn settings_step(context: &Context) -> Step {
    let config = context.config;
    let system = &config.system;
    let host = &system.hostname;
    let mut locales = vec![system.locale.as_str(), "en_US.UTF-8"];
    locales.dedup();
    let locale_gen = locales.iter().fold(String::new(), |mut text, locale| {
        let _ = writeln!(text, "{locale} UTF-8");
        text
    });
    let mut actions = vec![
        target_file("/etc/fstab", fstab(context)),
        Action::Link {
            target: format!("/usr/share/zoneinfo/{}", system.timezone),
            path: format!("{TARGET}/etc/localtime"),
        },
        run(Cmd::chroot("hwclock", ["--systohc"]).optional()),
        target_file("/etc/locale.gen", locale_gen),
        run(Cmd::chroot("locale-gen", [""; 0])),
        target_file("/etc/locale.conf", format!("LANG={}\n", system.locale)),
        target_file("/etc/hostname", format!("{host}\n")),
        target_file(
            "/etc/hosts",
            format!(
                "127.0.0.1 localhost\n::1       localhost\n127.0.1.1 {host}.localdomain {host}\n"
            ),
        ),
        target_file(
            "/etc/NetworkManager/conf.d/wifi-backend.conf",
            "[device]\nwifi.backend=iwd\n",
        ),
        target_file(
            "/etc/makepkg.conf.d/crucible.conf",
            "MAKEFLAGS=\"-j$(nproc)\"\n",
        ),
    ];
    if context.facts.wifi_profiles {
        actions.push(run(Cmd::new(
            "cp",
            [
                "--archive",
                "/var/lib/iwd/.",
                &format!("{TARGET}/var/lib/iwd/"),
            ],
        )
        .optional()));
    }
    if config.disk.zram {
        actions.push(target_file(
            "/etc/systemd/zram-generator.conf",
            "[zram0]\nzram-size = min(ram / 2, 8192)\ncompression-algorithm = zstd\n",
        ));
    }
    if config.packages.profile == Profile::Desktop {
        actions.push(target_file(
            "/etc/greetd/config.toml",
            "[terminal]\nvt = 1\n\n[default_session]\n\
             command = \"tuigreet --time --asterisks --cmd start-hyprland\"\nuser = \"greeter\"\n",
        ));
    }

    let mut services = vec![
        "NetworkManager.service",
        "systemd-timesyncd.service",
        "fstrim.timer",
        "systemd-boot-update.service",
    ];
    if system.ssh {
        services.push("sshd.service");
    }
    if config.packages.profile == Profile::Desktop {
        services.push("greetd.service");
    }
    let mut enable = vec![format!("--root={TARGET}"), "enable".into()];
    enable.extend(services.iter().map(ToString::to_string));
    actions.push(run(Cmd::new("systemctl", enable)));
    Step::new("Configure the system", 6, actions)
}

fn home(context: &Context) -> String {
    format!("/home/{}", context.config.user.name)
}

pub(super) fn user_step(context: &Context, hash: &str) -> Step {
    let user = &context.config.user;
    let name = &user.name;
    let mut actions = vec![
        run(Cmd::chroot(
            "useradd",
            [
                "--create-home",
                "--groups",
                "wheel",
                "--shell",
                &user.shell.path(),
                name,
            ],
        )),
        run(Cmd::chroot("chpasswd", ["--encrypted"]).input(format!("{name}:{hash}\n"))),
        // Administration goes through sudo.
        run(Cmd::chroot("passwd", ["--lock", "root"])),
        Action::Write {
            path: format!("{TARGET}/etc/sudoers.d/10-wheel"),
            contents: "%wheel ALL=(ALL:ALL) ALL\n".into(),
            mode: 0o440,
        },
    ];
    if !user.authorized_keys.is_empty() {
        let dir = format!("{TARGET}{}/.ssh", home(context));
        actions.push(run(Cmd::new("mkdir", ["--parents", "--mode=700", &dir])));
        actions.push(Action::Write {
            path: format!("{dir}/authorized_keys"),
            contents: user.authorized_keys.join("\n") + "\n",
            mode: 0o600,
        });
    }
    Step::new("Create the user", 2, actions)
}

pub(super) fn rust_step(context: &Context) -> Step {
    let name = &context.config.user.name;
    let home = home(context);
    // A command as the user, with the user's home for rustup to write to.
    let as_user = |args: &[&str]| {
        let mut all = vec![
            "-u".to_string(),
            name.clone(),
            "--".into(),
            "env".into(),
            // The live system points these at the toolchain of the stick.
            "--unset=RUSTUP_HOME".into(),
            "--unset=CARGO_HOME".into(),
            format!("HOME={home}"),
        ];
        all.extend(args.iter().map(ToString::to_string));
        Cmd::chroot("runuser", all)
    };

    let mut actions = Vec::new();
    if context.config.packages.dev_tools {
        actions.push(target_file(
            &format!("{home}/.cargo/config.toml"),
            "[build]\nrustc-wrapper = \"sccache\"\n",
        ));
    }
    actions.push(target_file(
        "/etc/profile.d/cargo-bin.sh",
        "append_path \"$HOME/.cargo/bin\"\n",
    ));
    if context.config.user.shell == Shell::Fish || context.config.packages.dev_tools {
        actions.push(target_file(
            "/etc/fish/conf.d/cargo-bin.fish",
            "fish_add_path --global --append $HOME/.cargo/bin\n",
        ));
    }
    if let Some(bundle) = &context.facts.rust_bundle {
        actions.push(run(Cmd::new(
            "cp",
            [
                "--recursive",
                "--no-target-directory",
                "--preserve=mode,timestamps,links",
                &bundle.display().to_string(),
                &format!("{TARGET}{home}/.rustup"),
            ],
        )));
    }
    // Files written above, or copied, belong to root.
    actions.push(run(Cmd::chroot(
        "chown",
        ["--recursive", &format!("{name}:{name}"), &home],
    )));
    match &context.facts.rust_bundle {
        None => actions.push(run(as_user(&["rustup", "default", "stable"]).optional())),
        Some(_) if !context.offline => {
            actions.push(run(as_user(&["rustup", "update", "stable"]).optional()));
        }
        Some(_) => {}
    }
    // Proves the toolchain works.
    let check = as_user(&["rustc", "--version"]);
    actions.push(run(if context.facts.rust_bundle.is_some() {
        check
    } else {
        check.optional()
    }));
    Step::new("Set up Rust", 8, actions)
}

pub(super) fn finish_step() -> Step {
    Step::new(
        "Finish",
        2,
        vec![
            // The databases of the stick's repositories mean nothing to the new system.
            run(Cmd::new(
                "rm",
                [
                    "--force",
                    &format!("{TARGET}/var/lib/pacman/sync/crucible.db"),
                    &format!("{TARGET}/var/lib/pacman/sync/crucible-aur.db"),
                ],
            )),
            run(Cmd::new("cp", [LOG, &format!("{TARGET}/var/log/crucible.log")]).optional()),
            run(Cmd::new("sync", [""; 0])),
        ],
    )
}
