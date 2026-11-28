//! The package sets. This is the single list: the installer picks from it and the USB build script
//! asks it (`crucible packages --all`) what to put on the stick.

use crate::config::{Config, Gpu, Profile, Shell};
use crate::facts::{Cpu, Facts, GpuVendor};
use std::collections::BTreeSet;

const BASE: &[&str] = &[
    "base",
    "linux",
    "linux-firmware",
    "mkinitcpio",
    "btrfs-progs",
    "dosfstools",
    "efibootmgr",
    "sudo",
    "networkmanager",
    "iwd",
    "vim",
    "man-db",
    "man-pages",
    // Rust is always there, with a C toolchain to link with.
    "rustup",
    "gcc",
];

const ZRAM: &str = "zram-generator";
const ENCRYPTION: &str = "cryptsetup";
const TPM2: &str = "tpm2-tss";
const SECURE_BOOT: &str = "sbctl";
const SSH: &str = "openssh";

const DEV_TOOLS: &[&str] = &[
    "base-devel",
    "git",
    "fish",
    "sccache",
    "cargo-nextest",
    "cargo-llvm-cov",
    "cargo-deny",
    "cargo-audit",
];

/// Built from the AUR by the USB build script; installed when the stick carries it.
pub const AUR: &str = "paru";

const DESKTOP: &[&str] = &[
    "hyprland",
    "xdg-desktop-portal-hyprland",
    "xdg-desktop-portal-gtk",
    "greetd",
    "greetd-tuigreet",
    "kitty",
    "hyprlauncher",
    "hyprpolkitagent",
    "waybar",
    "mako",
    "brightnessctl",
    "playerctl",
    "pipewire",
    "pipewire-alsa",
    "pipewire-pulse",
    "pipewire-jack",
    "wireplumber",
    "qt5-wayland",
    "qt6-wayland",
    "noto-fonts",
    "noto-fonts-emoji",
    "ttf-jetbrains-mono-nerd",
];

const fn drivers(vendor: GpuVendor) -> &'static [&'static str] {
    match vendor {
        GpuVendor::Amd => &["mesa", "vulkan-radeon"],
        GpuVendor::Intel => &["mesa", "vulkan-intel", "intel-media-driver"],
        GpuVendor::Nvidia => &["nvidia-open", "nvidia-utils", "libva-nvidia-driver"],
        GpuVendor::Virtual => &["mesa"],
    }
}

/// The graphics vendors to install drivers for.
#[must_use]
pub fn gpu_vendors(config: &Config, facts: &Facts) -> Vec<GpuVendor> {
    match config.packages.gpu {
        Gpu::Auto => facts.gpus.clone(),
        Gpu::Amd => vec![GpuVendor::Amd],
        Gpu::Intel => vec![GpuVendor::Intel],
        Gpu::Nvidia => vec![GpuVendor::Nvidia],
        Gpu::None => Vec::new(),
    }
}

const fn microcode(cpu: Cpu) -> Option<&'static str> {
    match cpu {
        Cpu::Amd => Some("amd-ucode"),
        Cpu::Intel => Some("intel-ucode"),
        Cpu::Other => None,
    }
}

/// What one installation installs, sorted and without repeats.
#[must_use]
pub fn selection(config: &Config, facts: &Facts) -> Vec<String> {
    let mut set: BTreeSet<&str> = BASE.iter().copied().collect();
    set.extend(microcode(facts.cpu));
    let wanted = [
        (config.disk.zram, ZRAM),
        (config.disk.encrypt, ENCRYPTION),
        (config.disk.tpm2, TPM2),
        (config.boot.secure_boot, SECURE_BOOT),
        (config.system.ssh, SSH),
        (config.user.shell == Shell::Fish, "fish"),
        (config.user.shell == Shell::Zsh, "zsh"),
    ];
    set.extend(wanted.iter().filter(|(on, _)| *on).map(|(_, name)| *name));
    if config.packages.dev_tools {
        set.extend(DEV_TOOLS);
        if facts.bundle.aur.is_some() {
            set.insert(AUR);
        }
    }
    if config.packages.profile == Profile::Desktop {
        set.extend(DESKTOP);
        for vendor in gpu_vendors(config, facts) {
            set.extend(drivers(vendor));
        }
    }
    set.extend(config.packages.extra.iter().map(String::as_str));
    set.into_iter().map(str::to_string).collect()
}

/// Every official package any installation can ask for, plus `extra`: the content of the stick.
#[must_use]
pub fn everything(extra: &[String]) -> Vec<String> {
    let mut set: BTreeSet<&str> = BASE
        .iter()
        .chain(DEV_TOOLS)
        .chain(DESKTOP)
        .copied()
        .collect();
    set.extend([ZRAM, ENCRYPTION, TPM2, SECURE_BOOT, SSH, "fish", "zsh"]);
    for cpu in [Cpu::Amd, Cpu::Intel] {
        if let Some(name) = microcode(cpu) {
            set.insert(name);
        }
    }
    for vendor in [GpuVendor::Amd, GpuVendor::Intel, GpuVendor::Nvidia] {
        set.extend(drivers(vendor));
    }
    set.extend(extra.iter().map(String::as_str));
    // paru comes from the AUR build; what it depends on is official.
    set.remove(AUR);
    set.into_iter().map(str::to_string).collect()
}
