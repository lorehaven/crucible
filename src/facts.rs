//! What the machine and the live medium offer.
//!
//! Everything is read from files under a root directory (plus `lsblk`), so tests can describe a
//! machine with a temporary directory.

use crate::plan::TARGET;
use quench_serde::{Value, json};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The directory on the USB stick that carries the packages.
pub const MEDIUM_DIR: &str = "/run/archiso/bootmnt/crucible";
/// The Rust toolchain of the live system, copied into the new one.
pub const RUSTUP_BUNDLE: &str = "/opt/crucible/rustup";
/// The volume label prefix of the sticks the build script makes.
pub const MEDIUM_LABEL: &str = "CRUCIBLE";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Cpu {
    Amd,
    Intel,
    #[default]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GpuVendor {
    Amd,
    Intel,
    Nvidia,
    Virtual,
}

impl GpuVendor {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Amd => "amd",
            Self::Intel => "intel",
            Self::Nvidia => "nvidia",
            Self::Virtual => "virtual",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskInfo {
    /// `/dev/vda`
    pub path: String,
    /// `vda`, the word to type to confirm erasing it.
    pub name: String,
    pub size: u64,
    pub model: String,
    pub transport: String,
    /// Why it must not be installed on.
    pub unusable: Option<String>,
}

impl DiskInfo {
    #[must_use]
    pub fn describe(&self) -> String {
        let model = if self.model.is_empty() {
            "disk"
        } else {
            &self.model
        };
        let transport = if self.transport.is_empty() {
            String::new()
        } else {
            format!(" ({})", self.transport)
        };
        format!(
            "{} - {model} {}{transport}",
            self.path,
            human_size(self.size)
        )
    }
}

/// Package repositories found on the medium.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Bundle {
    /// Official packages.
    pub repo: Option<PathBuf>,
    /// Packages built from the AUR (paru).
    pub aur: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub uefi: bool,
    /// The firmware accepts new Secure Boot keys.
    pub setup_mode: bool,
    pub secure_boot: bool,
    pub tpm2: bool,
    pub cpu: Cpu,
    pub ram_mib: u64,
    pub gpus: Vec<GpuVendor>,
    pub disks: Vec<DiskInfo>,
    pub bundle: Bundle,
    pub rust_bundle: Option<PathBuf>,
    /// Wi-Fi networks the live system knows, to carry over.
    pub wifi_profiles: bool,
    pub timezones: Vec<String>,
    pub locales: Vec<String>,
    pub keymaps: Vec<String>,
}

impl Facts {
    /// The facts of the running machine.
    pub fn probe() -> io::Result<Self> {
        let output = Command::new("lsblk")
            .args([
                "--json",
                "--bytes",
                "--output",
                "NAME,PATH,SIZE,TYPE,TRAN,RO,MODEL,LABEL,MOUNTPOINTS",
            ])
            .output()?;
        if !output.status.success() {
            return Err(io::Error::other("lsblk failed"));
        }
        let mut facts = Self::read(Path::new("/"));
        facts.disks = parse_lsblk(&String::from_utf8_lossy(&output.stdout))?;
        Ok(facts)
    }

    /// Everything but the disks, from the files under `root`.
    #[must_use]
    pub fn read(root: &Path) -> Self {
        let at = |path: &str| root.join(path.trim_start_matches('/'));
        let medium = at(MEDIUM_DIR);
        let repo = |dir: &str, name: &str| {
            let path = medium.join(dir);
            path.join(format!("{name}.db"))
                .exists()
                .then(|| Path::new(MEDIUM_DIR).join(dir))
        };
        Self {
            uefi: at("/sys/firmware/efi").is_dir(),
            setup_mode: efi_flag(&at("/sys/firmware/efi/efivars"), "SetupMode"),
            secure_boot: efi_flag(&at("/sys/firmware/efi/efivars"), "SecureBoot"),
            tpm2: fs::read_to_string(at("/sys/class/tpm/tpm0/tpm_version_major"))
                .is_ok_and(|version| version.trim() == "2"),
            cpu: parse_cpu(&fs::read_to_string(at("/proc/cpuinfo")).unwrap_or_default()),
            ram_mib: parse_ram(&fs::read_to_string(at("/proc/meminfo")).unwrap_or_default()),
            gpus: read_gpus(&at("/sys/bus/pci/devices")),
            disks: Vec::new(),
            bundle: Bundle {
                repo: repo("repo", "crucible"),
                aur: repo("aur", "crucible-aur"),
            },
            rust_bundle: at(RUSTUP_BUNDLE)
                .join("toolchains")
                .is_dir()
                .then(|| PathBuf::from(RUSTUP_BUNDLE)),
            wifi_profiles: fs::read_dir(at("/var/lib/iwd")).is_ok_and(|entries| {
                entries.flatten().any(|entry| {
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    [".psk", ".open", ".8021x"]
                        .iter()
                        .any(|suffix| name.ends_with(suffix))
                })
            }),
            timezones: parse_zones(
                &fs::read_to_string(at("/usr/share/zoneinfo/zone1970.tab")).unwrap_or_default(),
            ),
            locales: parse_locales(
                &fs::read_to_string(at("/usr/share/i18n/SUPPORTED")).unwrap_or_default(),
            ),
            keymaps: read_keymaps(&at("/usr/share/kbd/keymaps")),
        }
    }
}

/// A one-byte EFI variable; the first four bytes of the file are its attributes.
fn efi_flag(efivars: &Path, name: &str) -> bool {
    let path = efivars.join(format!("{name}-8be4df61-93ca-11d2-aa0d-00e098032b8c"));
    fs::read(path).is_ok_and(|bytes| bytes.get(4) == Some(&1))
}

#[must_use]
pub fn parse_cpu(cpuinfo: &str) -> Cpu {
    if cpuinfo.contains("AuthenticAMD") {
        Cpu::Amd
    } else if cpuinfo.contains("GenuineIntel") {
        Cpu::Intel
    } else {
        Cpu::Other
    }
}

#[must_use]
pub fn parse_ram(meminfo: &str) -> u64 {
    meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|kib| kib.parse::<u64>().ok())
        .map_or(0, |kib| kib / 1024)
}

/// The vendors of the display controllers (PCI class 0x03).
fn read_gpus(devices: &Path) -> Vec<GpuVendor> {
    let read = |path: PathBuf| fs::read_to_string(path).unwrap_or_default();
    let mut gpus: Vec<GpuVendor> = fs::read_dir(devices)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|device| read(device.path().join("class")).starts_with("0x03"))
        .filter_map(|device| match read(device.path().join("vendor")).trim() {
            "0x1002" => Some(GpuVendor::Amd),
            "0x8086" => Some(GpuVendor::Intel),
            "0x10de" => Some(GpuVendor::Nvidia),
            "0x1af4" | "0x1234" | "0x15ad" | "0x80ee" => Some(GpuVendor::Virtual),
            _ => None,
        })
        .collect();
    gpus.sort_unstable();
    gpus.dedup();
    gpus
}

/// The disks in the output of `lsblk --json --bytes`.
pub fn parse_lsblk(text: &str) -> io::Result<Vec<DiskInfo>> {
    let value = json::parse(text).map_err(|error| io::Error::other(error.to_string()))?;
    let devices = value["blockdevices"]
        .as_array()
        .ok_or_else(|| io::Error::other("lsblk reported no block devices"))?;
    Ok(devices
        .iter()
        .filter(|device| text_of(device, "type") == "disk")
        // Memory-backed devices show up as disks.
        .filter(|device| {
            let name = text_of(device, "name");
            !["zram", "ram", "fd"].iter().any(|p| name.starts_with(p))
        })
        .map(|device| DiskInfo {
            path: text_of(device, "path"),
            name: text_of(device, "name"),
            size: device["size"].as_u64().unwrap_or(0),
            model: text_of(device, "model").trim().to_string(),
            transport: text_of(device, "tran"),
            unusable: unusable(device),
        })
        .collect())
}

fn text_of(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_string()
}

/// Why a disk or anything on it rules the disk out.
fn unusable(device: &Value) -> Option<String> {
    if device["ro"].as_bool() == Some(true) {
        return Some("it is read-only".into());
    }
    if text_of(device, "label").starts_with(MEDIUM_LABEL) {
        return Some("it is an installation medium".into());
    }
    for mount in device["mountpoints"].as_array().into_iter().flatten() {
        let Some(mount) = mount.as_str() else {
            continue;
        };
        if mount.starts_with("/run/archiso") {
            return Some("it is the medium running this installer".into());
        }
        // Our own mounts are left over from an earlier attempt and are unmounted first.
        if !Path::new(mount).starts_with(TARGET) {
            return Some(format!("it is in use ({mount})"));
        }
    }
    device["children"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(unusable)
}

#[must_use]
pub fn parse_zones(table: &str) -> Vec<String> {
    let mut zones: Vec<String> = table
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split('\t').nth(2))
        .map(str::to_string)
        .collect();
    if !zones.is_empty() {
        zones.push("UTC".into());
        zones.sort_unstable();
    }
    zones
}

#[must_use]
pub fn parse_locales(supported: &str) -> Vec<String> {
    supported
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once(' '))
        .filter(|(_, charset)| charset.trim() == "UTF-8")
        .map(|(name, _)| name.to_string())
        .filter(|name| name.contains(".UTF-8"))
        .collect()
}

fn read_keymaps(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.path().is_dir() {
                pending.push(entry.path());
            } else if let Some(name) = entry.file_name().to_string_lossy().strip_suffix(".map.gz") {
                found.push(name.to_string());
            }
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// `476.9 GiB`
#[must_use]
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut unit = 0;
    let mut scale = 1u64;
    while unit + 1 < UNITS.len() && bytes / scale >= 1024 {
        scale *= 1024;
        unit += 1;
    }
    if unit == 0 {
        return format!("{bytes} B");
    }
    let tenths = (u128::from(bytes) * 10 + u128::from(scale) / 2) / u128::from(scale);
    format!("{}.{} {}", tenths / 10, tenths % 10, UNITS[unit])
}
