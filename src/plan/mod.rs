//! From a configuration to the list of things to do.
//!
//! Planning changes nothing and reads nothing: the same inputs give the same plan, so a dry run
//! shows exactly what an installation does. Filesystem identifiers are chosen up front ([`Ids`])
//! instead of being read back from the disk.

mod boot;
mod disk;
mod system;

use crate::config::{Config, Source};
use crate::facts::Facts;
use crate::packages;
use crate::secret::Secret;
use quench_core::uuid::Uuid;
use std::fmt;

/// Where the new system is mounted: a directory of the installer's own, so that only its mounts are
/// ever taken for leftovers and unmounted.
pub const TARGET: &str = "/run/crucible/target";
/// Scratch space of the installer on the live system.
pub const WORK: &str = "/run/crucible";
/// The log of an installation, copied into the new system at its end.
pub const LOG: &str = "/var/log/crucible.log";
/// The name of the opened encrypted root.
pub const MAPPER: &str = "cryptroot";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OnFailure {
    /// The installation fails.
    #[default]
    Stop,
    /// It is reported and the installation goes on.
    Warn,
    /// Expected now and then, such as unmounting what is not mounted.
    Ignore,
}

/// One program to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cmd {
    pub program: String,
    pub args: Vec<String>,
    /// Fed to standard input; may hold a password, so it is never printed.
    pub stdin: Option<Secret>,
    /// What a failure means.
    pub on_failure: OnFailure,
}

impl Cmd {
    #[must_use]
    pub fn new<I, S>(program: &str, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
            stdin: None,
            on_failure: OnFailure::Stop,
        }
    }

    /// The same program run inside the new system.
    #[must_use]
    pub fn chroot<I, S>(program: &str, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut all = vec![TARGET.to_string(), program.to_string()];
        all.extend(args.into_iter().map(Into::into));
        Self::new("arch-chroot", all)
    }

    #[must_use]
    pub fn input(mut self, stdin: impl Into<String>) -> Self {
        self.stdin = Some(Secret::new(stdin));
        self
    }

    #[must_use]
    pub const fn optional(mut self) -> Self {
        self.on_failure = OnFailure::Warn;
        self
    }

    #[must_use]
    pub const fn ignoring_failure(mut self) -> Self {
        self.on_failure = OnFailure::Ignore;
        self
    }
}

impl fmt::Display for Cmd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.program)?;
        for arg in &self.args {
            if arg.is_empty() || arg.contains([' ', '"', '\'', '(', ')']) {
                write!(f, " '{}'", arg.replace('\'', r"'\''"))?;
            } else {
                write!(f, " {arg}")?;
            }
        }
        if self.stdin.is_some() {
            f.write_str(" < (input)")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Run(Cmd),
    /// Creates or replaces a file, and the directories above it.
    Write {
        path: String,
        contents: String,
        mode: u32,
    },
    /// Creates or replaces a symbolic link.
    Link {
        target: String,
        path: String,
    },
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Run(cmd) => write!(f, "{cmd}"),
            Self::Write { path, mode, .. } => write!(f, "write {path} ({mode:o})"),
            Self::Link { target, path } => write!(f, "link {path} -> {target}"),
        }
    }
}

const fn run(cmd: Cmd) -> Action {
    Action::Run(cmd)
}

/// A world-readable file.
fn write(path: impl Into<String>, contents: impl Into<String>) -> Action {
    Action::Write {
        path: path.into(),
        contents: contents.into(),
        mode: 0o644,
    }
}

/// A file inside the new system.
fn target_file(path: &str, contents: impl Into<String>) -> Action {
    write(format!("{TARGET}{path}"), contents)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub title: String,
    /// The share of the progress bar.
    pub weight: u32,
    pub actions: Vec<Action>,
}

impl Step {
    fn new(title: &str, weight: u32, actions: Vec<Action>) -> Self {
        Self {
            title: title.into(),
            weight,
            actions,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// Run after the steps, whether they succeeded or not.
    pub teardown: Vec<Cmd>,
    /// Things the user should know before or after.
    pub notes: Vec<String>,
}

/// The identifiers given to the new filesystems.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ids {
    /// A FAT volume id, eight hex digits.
    pub esp: String,
    pub root: String,
    pub luks: String,
}

impl Ids {
    #[must_use]
    pub fn random() -> Self {
        let bytes = *Uuid::new_v4().as_bytes();
        Self {
            esp: format!(
                "{:08X}",
                u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
            ),
            root: Uuid::new_v4().to_string(),
            luks: Uuid::new_v4().to_string(),
        }
    }

    /// The ESP id the way `/dev/disk/by-uuid` and fstab spell it.
    #[must_use]
    pub fn esp_uuid(&self) -> String {
        format!("{}-{}", &self.esp[..4], &self.esp[4..])
    }
}

/// The passwords an installation needs.
#[derive(Debug, Clone, Default)]
pub struct Secrets {
    /// The user's crypt hash.
    pub password_hash: Option<String>,
    pub passphrase: Option<Secret>,
}

/// The values the steps share, resolved once.
struct Context<'a> {
    config: &'a Config,
    facts: &'a Facts,
    ids: &'a Ids,
    offline: bool,
    packages: Vec<String>,
}

/// The path of partition `number` of a disk: `/dev/sda1`, `/dev/nvme0n1p1`.
#[must_use]
pub fn partition(disk: &str, number: u32) -> String {
    let separator = if disk.ends_with(|c: char| c.is_ascii_digit()) {
        "p"
    } else {
        ""
    };
    format!("{disk}{separator}{number}")
}

/// Whether the packages come from the stick.
#[must_use]
pub const fn is_offline(config: &Config, facts: &Facts) -> bool {
    match config.packages.source {
        Source::Offline => true,
        Source::Online => false,
        Source::Auto => facts.bundle.repo.is_some(),
    }
}

/// The plan that installs `config` on this machine.
///
/// # Errors
///
/// Every problem of the configuration, or the password that is missing.
pub fn plan(
    config: &Config,
    facts: &Facts,
    secrets: &Secrets,
    ids: &Ids,
) -> Result<Plan, Vec<String>> {
    let mut problems = config.problems(facts);
    let hash = secrets
        .password_hash
        .as_ref()
        .or(config.user.password_hash.as_ref());
    if hash.is_none() {
        problems.push("no user password is set".into());
    }
    if config.disk.encrypt
        && secrets
            .passphrase
            .as_ref()
            .is_none_or(|p| p.expose().is_empty())
    {
        problems.push("no disk passphrase is set".into());
    }
    let (Some(hash), Some(device), true) = (hash, &config.disk.device, problems.is_empty()) else {
        return Err(problems);
    };

    let context = Context {
        config,
        facts,
        ids,
        offline: is_offline(config, facts),
        packages: packages::selection(config, facts),
    };
    let mut steps = vec![system::preflight(&context), disk::partition_step(device)];
    if let Some(passphrase) = secrets.passphrase.as_ref().filter(|_| config.disk.encrypt) {
        steps.push(disk::encrypt_step(&context, device, passphrase));
    }
    steps.extend([
        disk::filesystems_step(&context, device),
        boot::prepare_step(&context),
        system::packages_step(&context),
        system::settings_step(&context),
        system::user_step(&context, hash),
        system::rust_step(&context),
        boot::loader_step(&context),
        system::finish_step(),
    ]);
    Ok(Plan {
        steps,
        teardown: disk::teardown(config.disk.encrypt),
        notes: notes(&context),
    })
}

fn notes(context: &Context) -> Vec<String> {
    let config = context.config;
    let mut notes = Vec::new();
    if config.boot.secure_boot && !context.facts.setup_mode {
        notes.push(
            "Secure Boot keys are created but not enrolled: put the firmware in Setup Mode, then \
             run 'sudo sbctl enroll-keys --microsoft'."
                .into(),
        );
    }
    if config.boot.secure_boot && context.facts.setup_mode {
        notes.push("Secure Boot keys are enrolled; enable Secure Boot in the firmware.".into());
    }
    if config.disk.tpm2 {
        notes.push(
            "After the first boot (with Secure Boot in its final state) run \
             'sudo crucible-tpm-enroll' to unlock the disk with the TPM."
                .into(),
        );
    }
    if config.packages.dev_tools && context.facts.bundle.aur.is_none() {
        notes.push("paru is left out: this medium carries no AUR packages.".into());
    }
    notes
}
