//! The wanted system, as the TOML file that replays an installation.

use crate::facts::Facts;
use quench_serde::{Deserialize, Serialize, toml};
use std::fs;
use std::path::Path;

/// The smallest disk an installation is allowed on.
pub const MIN_DISK_BYTES: u64 = 16 * 1024 * 1024 * 1024;

/// Where the installer looks for a configuration baked into the USB stick.
pub const EMBEDDED_CONFIG: &str = "/run/archiso/bootmnt/crucible/config.toml";

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub system: System,
    pub disk: Disk,
    pub boot: Boot,
    pub user: User,
    pub packages: Packages,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct System {
    pub hostname: String,
    pub timezone: String,
    pub locale: String,
    /// Console keymap, as `loadkeys` takes it.
    pub keymap: String,
    /// Enable the OpenSSH server.
    pub ssh: bool,
}

impl Default for System {
    fn default() -> Self {
        Self {
            hostname: "arch".into(),
            timezone: "UTC".into(),
            locale: "en_US.UTF-8".into(),
            keymap: "us".into(),
            ssh: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Disk {
    /// The whole disk to erase, such as `/dev/nvme0n1`.
    pub device: Option<String>,
    /// LUKS2 on the root partition.
    pub encrypt: bool,
    /// For unattended installs: a file whose first line is the passphrase.
    pub passphrase_file: Option<String>,
    /// Prepare TPM2 unlocking; it is enrolled on the installed system.
    pub tpm2: bool,
    /// Compressed swap in memory.
    pub zram: bool,
}

impl Default for Disk {
    fn default() -> Self {
        Self {
            device: None,
            encrypt: false,
            passphrase_file: None,
            tpm2: false,
            zram: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Boot {
    /// Sign the boot loader and kernel images with the machine's own keys.
    pub secure_boot: bool,
    /// Extra kernel command line parameters.
    pub kernel_params: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shell {
    #[default]
    Bash,
    Zsh,
    Fish,
}

impl Shell {
    pub const ALL: [Self; 3] = [Self::Bash, Self::Zsh, Self::Fish];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Bash => "bash",
            Self::Zsh => "zsh",
            Self::Fish => "fish",
        }
    }

    #[must_use]
    pub fn path(self) -> String {
        format!("/usr/bin/{}", self.name())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct User {
    pub name: String,
    /// A crypt hash (`openssl passwd -6`). Without one the password is asked for.
    pub password_hash: Option<String>,
    pub shell: Shell,
    /// Public keys allowed to log in over SSH.
    pub authorized_keys: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// The packages on the stick when it carries them, the mirrors otherwise.
    #[default]
    Auto,
    /// Only the packages on the stick.
    Offline,
    /// The latest packages from the mirrors.
    Online,
}

impl Source {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Offline, Self::Online];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Offline => "offline",
            Self::Online => "online",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    /// Console only.
    #[default]
    Minimal,
    /// Hyprland, greetd and `PipeWire`.
    Desktop,
}

impl Profile {
    pub const ALL: [Self; 2] = [Self::Minimal, Self::Desktop];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::Desktop => "desktop",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Gpu {
    /// Drivers for every graphics card found.
    #[default]
    Auto,
    Amd,
    Intel,
    Nvidia,
    None,
}

impl Gpu {
    pub const ALL: [Self; 5] = [Self::Auto, Self::Amd, Self::Intel, Self::Nvidia, Self::None];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Amd => "amd",
            Self::Intel => "intel",
            Self::Nvidia => "nvidia",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Packages {
    pub source: Source,
    pub profile: Profile,
    pub gpu: Gpu,
    /// git, fish, paru, sccache and the cargo tools.
    pub dev_tools: bool,
    pub extra: Vec<String>,
}

impl Default for Packages {
    fn default() -> Self {
        Self {
            source: Source::Auto,
            profile: Profile::Minimal,
            gpu: Gpu::Auto,
            dev_tools: true,
            extra: Vec::new(),
        }
    }
}

impl Config {
    /// Reads and parses a TOML file.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        Self::parse(&text).map_err(|error| format!("{}: {error}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|error| error.to_string())
    }

    pub fn to_toml(&self) -> Result<String, String> {
        toml::to_string_pretty(self).map_err(|error| error.to_string())
    }

    /// Everything that stops an installation, apart from missing passwords. Empty means good.
    ///
    /// Values end up in files and command lines of the new system, so each is held to a strict form.
    #[must_use]
    pub fn problems(&self, facts: &Facts) -> Vec<String> {
        let mut problems = Vec::new();
        if !facts.uefi {
            problems.push("the machine was not booted in UEFI mode".into());
        }
        self.disk_problems(facts, &mut problems);
        self.system_problems(facts, &mut problems);
        self.user_problems(&mut problems);
        for name in &self.packages.extra {
            if !is_package_name(name) {
                problems.push(format!("'{name}' is not a package name"));
            }
        }
        for param in &self.boot.kernel_params {
            if param.is_empty() || !param.chars().all(|c| c.is_ascii_graphic()) {
                problems.push(format!("'{param}' is not a kernel parameter"));
            }
        }
        if self.packages.source == Source::Offline && facts.bundle.repo.is_none() {
            problems.push("offline installation needs the package bundle of the USB stick".into());
        }
        if self.disk.tpm2 && !self.disk.encrypt {
            problems.push("TPM2 unlocking needs disk encryption".into());
        }
        if self.disk.tpm2 && !facts.tpm2 {
            problems.push("no TPM2 device was found".into());
        }
        problems
    }

    fn disk_problems(&self, facts: &Facts, problems: &mut Vec<String>) {
        let Some(device) = self.disk.device.as_deref() else {
            problems.push("no disk is selected".into());
            return;
        };
        let Some(disk) = facts.disks.iter().find(|disk| disk.path == device) else {
            problems.push(format!("{device} is not a disk of this machine"));
            return;
        };
        if let Some(reason) = &disk.unusable {
            problems.push(format!("{device} cannot be used: {reason}"));
        }
        if disk.size < MIN_DISK_BYTES {
            problems.push(format!("{device} is smaller than 16 GiB"));
        }
    }

    fn system_problems(&self, facts: &Facts, problems: &mut Vec<String>) {
        let system = &self.system;
        if !is_hostname(&system.hostname) {
            problems.push("the hostname takes letters, digits and inner hyphens".into());
        }
        let zone = &system.timezone;
        if !is_plain(zone, "/_+-") || zone.starts_with('/') || !known(&facts.timezones, zone) {
            problems.push(format!("unknown time zone '{zone}'"));
        }
        let locale = &system.locale;
        if !is_plain(locale, "_.@-") || !locale.ends_with(".UTF-8") && !locale.contains(".UTF-8@") {
            problems.push(format!("'{locale}' is not a UTF-8 locale"));
        } else if !known(&facts.locales, locale) {
            problems.push(format!("unknown locale '{locale}'"));
        }
        let keymap = &system.keymap;
        if !is_plain(keymap, "_.-") || !known(&facts.keymaps, keymap) {
            problems.push(format!("unknown keymap '{keymap}'"));
        }
    }

    fn user_problems(&self, problems: &mut Vec<String>) {
        let user = &self.user;
        if user.name.is_empty() {
            problems.push("no user name is set".into());
        } else if !is_username(&user.name) {
            problems.push(
                "the user name takes a-z, digits, '_' and '-', starting with a letter or '_'"
                    .into(),
            );
        }
        if let Some(hash) = &user.password_hash
            && (!hash.starts_with('$') || hash.contains([':', '\n', '\r']))
        {
            problems.push("password_hash is not a crypt hash".into());
        }
        if user
            .authorized_keys
            .iter()
            .any(|key| key.contains(['\n', '\r']))
        {
            problems.push("an authorized key must be a single line".into());
        }
    }
}

/// An unknown list (not found on this machine) accepts anything of the right form.
fn known(list: &[String], value: &str) -> bool {
    list.is_empty() || list.iter().any(|item| item == value)
}

/// Letters, digits and the characters of `also`; not empty and without `..`.
fn is_plain(value: &str, also: &str) -> bool {
    !value.is_empty()
        && !value.contains("..")
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || also.contains(c))
}

#[must_use]
pub fn is_hostname(name: &str) -> bool {
    name.len() <= 63 && is_plain(name, "-") && !name.starts_with('-') && !name.ends_with('-')
}

#[must_use]
pub fn is_username(name: &str) -> bool {
    let mut chars = name.chars();
    let first = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c == '_');
    first
        && name.len() <= 32
        && name != "root"
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-".contains(c))
}

#[must_use]
pub fn is_package_name(name: &str) -> bool {
    !name.starts_with(['-', '.']) && is_plain(name, "@._+-")
}
