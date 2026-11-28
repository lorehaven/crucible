//! The state of the installer's screens and what each key does. No terminal in here.

use crate::config::{Config, Gpu, Profile, Shell, Source};
use crate::exec::Event;
use crate::facts::{DiskInfo, Facts};
use crate::plan::is_offline;
use crate::secret::Secret;
use quench_cli::keys::{KeyCode, KeyEvent};
use std::collections::VecDeque;

/// How much program output the progress screen keeps.
const OUTPUT_LINES: usize = 200;
/// The shortest password the screens accept.
const MIN_PASSWORD: usize = 1;

/// A line of the main menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Disk,
    Encrypt,
    Passphrase,
    Tpm2,
    SecureBoot,
    Zram,
    Profile,
    Gpu,
    DevTools,
    Source,
    Extra,
    Hostname,
    Username,
    Password,
    Shell,
    Ssh,
    Timezone,
    Locale,
    Keymap,
    Install,
}

impl Item {
    const ALL: [Self; 20] = [
        Self::Keymap,
        Self::Disk,
        Self::Encrypt,
        Self::Passphrase,
        Self::Tpm2,
        Self::SecureBoot,
        Self::Zram,
        Self::Profile,
        Self::Gpu,
        Self::DevTools,
        Self::Source,
        Self::Extra,
        Self::Hostname,
        Self::Username,
        Self::Password,
        Self::Shell,
        Self::Ssh,
        Self::Timezone,
        Self::Locale,
        Self::Install,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Disk => "Disk",
            Self::Encrypt => "Encryption",
            Self::Passphrase => "Passphrase",
            Self::Tpm2 => "TPM2 unlock",
            Self::SecureBoot => "Secure Boot",
            Self::Zram => "Swap (zram)",
            Self::Profile => "Profile",
            Self::Gpu => "GPU driver",
            Self::DevTools => "Dev toolset",
            Self::Source => "Packages",
            Self::Extra => "Extra packages",
            Self::Hostname => "Hostname",
            Self::Username => "User",
            Self::Password => "Password",
            Self::Shell => "Shell",
            Self::Ssh => "SSH server",
            Self::Timezone => "Time zone",
            Self::Locale => "Locale",
            Self::Keymap => "Keyboard",
            Self::Install => "Install",
        }
    }
}

/// One entry of a list to pick from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub value: String,
    pub label: String,
    /// Why it cannot be picked.
    pub blocked: Option<String>,
}

impl Choice {
    fn plain(value: impl Into<String>) -> Self {
        let value = value.into();
        Self {
            label: value.clone(),
            value,
            blocked: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Select {
    pub item: Item,
    pub choices: Vec<Choice>,
    /// Typed to narrow the list down.
    pub filter: String,
    /// Position among the shown choices.
    pub cursor: usize,
}

impl Select {
    /// The choices that match the filter.
    #[must_use]
    pub fn shown(&self) -> Vec<&Choice> {
        let needle = self.filter.to_lowercase();
        self.choices
            .iter()
            .filter(|choice| choice.label.to_lowercase().contains(&needle))
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub item: Item,
    pub buffer: String,
    pub secret: bool,
    /// The first entry of a password, while its repetition is typed.
    pub first: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Progress {
    /// Titles of the steps begun so far; the last one is running.
    pub steps: Vec<String>,
    pub total: usize,
    pub percent: u8,
    /// Where the running step ends.
    pub step_end: u8,
    pub step_start: u8,
    pub output: VecDeque<String>,
    pub warnings: Vec<String>,
    /// Set once the installation is over.
    pub result: Option<Result<(), String>>,
}

impl Progress {
    fn push(&mut self, line: String) {
        if self.output.len() == OUTPUT_LINES {
            self.output.pop_front();
        }
        self.output.push_back(line);
    }

    pub fn apply(&mut self, event: Event) {
        match event {
            Event::Step {
                total,
                title,
                from,
                to,
                ..
            } => {
                self.steps.push(title);
                self.total = total;
                self.percent = from;
                self.step_start = from;
                self.step_end = to;
            }
            Event::Action(action) => self.push(format!("$ {action}")),
            Event::Output(line) => {
                // pacman counts its work as "(12/345) installing ...".
                if let Some(share) = counter(&line) {
                    let span = u32::from(self.step_end.saturating_sub(self.step_start));
                    let at = u32::from(self.step_start) + span * share / 100;
                    self.percent = self.percent.max(u8::try_from(at).unwrap_or(100));
                }
                self.push(line);
            }
            Event::Warning(warning) => {
                self.push(format!("warning: {warning}"));
                self.warnings.push(warning);
            }
            Event::Finished(result) => {
                if result.is_ok() {
                    self.percent = 100;
                }
                self.result = Some(result);
            }
        }
    }
}

/// The share done, in percent, of a leading `(done/all)`.
fn counter(line: &str) -> Option<u32> {
    let (done, rest) = line.trim_start().strip_prefix('(')?.split_once('/')?;
    let (all, _) = rest.split_once(')')?;
    let done: u32 = done.trim().parse().ok()?;
    let all: u32 = all.trim().parse().ok()?;
    (all > 0 && done <= all).then(|| done * 100 / all)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    Menu,
    Select(Select),
    Input(Input),
    /// The last look before the disk is erased; `typed` must become the disk's name.
    Review {
        typed: String,
    },
    Running(Progress),
}

/// What the program around the screens has to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Quit,
    LoadKeymap(String),
    Save,
    Install,
    Reboot,
}

#[derive(Debug)]
pub struct App {
    pub config: Config,
    pub facts: Facts,
    pub password: Option<Secret>,
    pub passphrase: Option<Secret>,
    pub screen: Screen,
    /// The selected line of the menu.
    pub cursor: usize,
    pub message: Option<String>,
    /// Nothing is written to any disk.
    pub dry_run: bool,
    /// Shown after the installation.
    pub notes: Vec<String>,
}

impl App {
    #[must_use]
    pub const fn new(config: Config, facts: Facts, dry_run: bool) -> Self {
        Self {
            config,
            facts,
            password: None,
            passphrase: None,
            screen: Screen::Menu,
            cursor: 0,
            message: None,
            dry_run,
            notes: Vec::new(),
        }
    }

    /// The menu lines that apply to the current choices.
    #[must_use]
    pub fn items(&self) -> Vec<Item> {
        let config = &self.config;
        Item::ALL
            .into_iter()
            .filter(|item| match item {
                Item::Passphrase => config.disk.encrypt,
                Item::Tpm2 => config.disk.encrypt && self.facts.tpm2,
                Item::Gpu => config.packages.profile == Profile::Desktop,
                _ => true,
            })
            .collect()
    }

    /// The current value of a menu line, as shown.
    #[must_use]
    pub fn value(&self, item: Item) -> String {
        let config = &self.config;
        let on = |flag: bool| if flag { "on" } else { "off" }.to_string();
        let unset = || "(not set)".to_string();
        let text = |value: &str| {
            if value.is_empty() {
                unset()
            } else {
                value.to_string()
            }
        };
        match item {
            Item::Disk => config.disk.device.as_ref().map_or_else(unset, |device| {
                self.facts
                    .disks
                    .iter()
                    .find(|disk| &disk.path == device)
                    .map_or_else(|| device.clone(), DiskInfo::describe)
            }),
            Item::Encrypt if config.disk.encrypt => "LUKS2".into(),
            Item::Encrypt => on(false),
            Item::Passphrase => self
                .passphrase
                .as_ref()
                .map_or_else(unset, |_| "set".into()),
            Item::Tpm2 => on(config.disk.tpm2),
            Item::SecureBoot => {
                let mode = if self.facts.setup_mode {
                    " (firmware in Setup Mode)"
                } else if config.boot.secure_boot {
                    " (keys enrolled later)"
                } else {
                    ""
                };
                on(config.boot.secure_boot) + mode
            }
            Item::Zram => on(config.disk.zram),
            Item::Profile if config.packages.profile == Profile::Desktop => {
                "desktop (Hyprland)".into()
            }
            Item::Profile => config.packages.profile.name().into(),
            Item::Gpu => {
                if config.packages.gpu == Gpu::Auto {
                    let found: Vec<&str> = self.facts.gpus.iter().map(|g| g.name()).collect();
                    format!("auto ({})", text(&found.join(", ")))
                } else {
                    config.packages.gpu.name().into()
                }
            }
            Item::DevTools => on(config.packages.dev_tools),
            Item::Source => {
                let from = if is_offline(config, &self.facts) {
                    "from this stick (offline)"
                } else {
                    "latest from the mirrors"
                };
                format!("{}: {from}", config.packages.source.name())
            }
            Item::Extra => text(&config.packages.extra.join(" ")),
            Item::Hostname => text(&config.system.hostname),
            Item::Username => text(&config.user.name),
            Item::Password => {
                if self.password.is_some() {
                    "set".into()
                } else if config.user.password_hash.is_some() {
                    "from the configuration".into()
                } else {
                    unset()
                }
            }
            Item::Shell => config.user.shell.name().into(),
            Item::Ssh => on(config.system.ssh),
            Item::Timezone => text(&config.system.timezone),
            Item::Locale => text(&config.system.locale),
            Item::Keymap => text(&config.system.keymap),
            Item::Install => String::new(),
        }
    }

    /// Why the installation cannot start yet.
    #[must_use]
    pub fn problems(&self) -> Vec<String> {
        let mut problems = self.config.problems(&self.facts);
        if self.password.is_none() && self.config.user.password_hash.is_none() {
            problems.push("no user password is set".into());
        }
        if self.config.disk.encrypt && self.passphrase.is_none() {
            problems.push("no disk passphrase is set".into());
        }
        problems
    }

    /// The name of the chosen disk.
    #[must_use]
    pub fn disk_name(&self) -> Option<&str> {
        let device = self.config.disk.device.as_deref()?;
        self.facts
            .disks
            .iter()
            .find(|disk| disk.path == device)
            .map(|disk| disk.name.as_str())
    }

    pub fn handle(&mut self, key: KeyEvent) -> Option<Effect> {
        let ctrl_c = key.modifiers.ctrl && key.code == KeyCode::Char('c');
        match std::mem::replace(&mut self.screen, Screen::Menu) {
            Screen::Menu if ctrl_c => Some(Effect::Quit),
            Screen::Menu => self.menu(key.code),
            // Ctrl-C leaves any editor.
            Screen::Select(_) | Screen::Input(_) | Screen::Review { .. } if ctrl_c => None,
            Screen::Select(select) => self.select(select, key.code),
            Screen::Input(input) => {
                self.input(input, key);
                None
            }
            Screen::Review { typed } => self.review(typed, key.code),
            Screen::Running(progress) => {
                let effect = match (&progress.result, key.code) {
                    (Some(Ok(())), KeyCode::Char('r')) => Some(Effect::Reboot),
                    (Some(_), KeyCode::Char('q')) => Some(Effect::Quit),
                    // A failed attempt can be corrected and repeated.
                    (Some(Err(_)), KeyCode::Esc | KeyCode::Enter) => return None,
                    _ => None,
                };
                self.screen = Screen::Running(progress);
                effect
            }
        }
    }

    fn menu(&mut self, code: KeyCode) -> Option<Effect> {
        let items = self.items();
        let last = items.len() - 1;
        self.cursor = self.cursor.min(last);
        self.message = None;
        match code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.cursor = self.cursor.checked_sub(1).unwrap_or(last);
            }
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => {
                self.cursor = if self.cursor == last {
                    0
                } else {
                    self.cursor + 1
                };
            }
            KeyCode::Home | KeyCode::PageUp => self.cursor = 0,
            KeyCode::End | KeyCode::PageDown => self.cursor = last,
            KeyCode::Enter | KeyCode::Char(' ') => self.open(items[self.cursor]),
            KeyCode::Char('s') => return Some(Effect::Save),
            KeyCode::Char('q') => return Some(Effect::Quit),
            _ => {}
        }
        None
    }

    /// Enter on a menu line: switch it, or open its editor.
    fn open(&mut self, item: Item) {
        let config = &mut self.config;
        match item {
            Item::Encrypt => {
                config.disk.encrypt = !config.disk.encrypt;
                if !config.disk.encrypt {
                    config.disk.tpm2 = false;
                    self.passphrase = None;
                } else if self.passphrase.is_none() {
                    self.edit(Item::Passphrase, String::new(), true);
                }
            }
            Item::Tpm2 => config.disk.tpm2 = !config.disk.tpm2,
            Item::SecureBoot => config.boot.secure_boot = !config.boot.secure_boot,
            Item::Zram => config.disk.zram = !config.disk.zram,
            Item::DevTools => config.packages.dev_tools = !config.packages.dev_tools,
            Item::Ssh => config.system.ssh = !config.system.ssh,
            Item::Hostname => {
                let value = config.system.hostname.clone();
                self.edit(item, value, false);
            }
            Item::Username => {
                let value = config.user.name.clone();
                self.edit(item, value, false);
            }
            Item::Extra => {
                let value = config.packages.extra.join(" ");
                self.edit(item, value, false);
            }
            Item::Password | Item::Passphrase => self.edit(item, String::new(), true),
            Item::Install => self.begin_review(),
            Item::Disk
            | Item::Profile
            | Item::Gpu
            | Item::Source
            | Item::Shell
            | Item::Timezone
            | Item::Locale
            | Item::Keymap => self.choose(item),
        }
    }

    fn edit(&mut self, item: Item, buffer: String, secret: bool) {
        self.screen = Screen::Input(Input {
            item,
            buffer,
            secret,
            first: None,
        });
    }

    fn choose(&mut self, item: Item) {
        let config = &self.config;
        let plain = |list: &[String]| list.iter().map(Choice::plain).collect::<Vec<_>>();
        let (choices, current) = match item {
            Item::Disk => (
                self.facts
                    .disks
                    .iter()
                    .map(|disk| Choice {
                        value: disk.path.clone(),
                        label: disk.describe(),
                        blocked: disk.unusable.clone(),
                    })
                    .collect(),
                config.disk.device.clone().unwrap_or_default(),
            ),
            Item::Profile => (
                Profile::ALL.map(|p| Choice::plain(p.name())).to_vec(),
                config.packages.profile.name().into(),
            ),
            Item::Gpu => (
                Gpu::ALL.map(|g| Choice::plain(g.name())).to_vec(),
                config.packages.gpu.name().into(),
            ),
            Item::Source => (
                Source::ALL.map(|s| Choice::plain(s.name())).to_vec(),
                config.packages.source.name().into(),
            ),
            Item::Shell => (
                Shell::ALL.map(|s| Choice::plain(s.name())).to_vec(),
                config.user.shell.name().into(),
            ),
            Item::Timezone => (plain(&self.facts.timezones), config.system.timezone.clone()),
            Item::Locale => (plain(&self.facts.locales), config.system.locale.clone()),
            Item::Keymap => (plain(&self.facts.keymaps), config.system.keymap.clone()),
            _ => return,
        };
        if choices.is_empty() {
            // Nothing to list on this machine: type it instead.
            if item == Item::Disk {
                self.message = Some("no disks were found".into());
            } else {
                self.edit(item, current, false);
            }
            return;
        }
        let cursor = choices
            .iter()
            .position(|choice| choice.value == current)
            .unwrap_or(0);
        self.screen = Screen::Select(Select {
            item,
            choices,
            filter: String::new(),
            cursor,
        });
    }

    fn select(&mut self, mut select: Select, code: KeyCode) -> Option<Effect> {
        let count = select.shown().len();
        let last = count.saturating_sub(1);
        match code {
            KeyCode::Esc => return None,
            KeyCode::Up => select.cursor = select.cursor.checked_sub(1).unwrap_or(last),
            KeyCode::Down | KeyCode::Tab => {
                select.cursor = if select.cursor >= last {
                    0
                } else {
                    select.cursor + 1
                };
            }
            KeyCode::PageUp => select.cursor = select.cursor.saturating_sub(10),
            KeyCode::PageDown => select.cursor = (select.cursor + 10).min(last),
            KeyCode::Home => select.cursor = 0,
            KeyCode::End => select.cursor = last,
            KeyCode::Backspace => {
                select.filter.pop();
                select.cursor = 0;
            }
            KeyCode::Char(c) => {
                select.filter.push(c);
                select.cursor = 0;
            }
            KeyCode::Enter => {
                if let Some(choice) = select.shown().get(select.cursor).copied() {
                    if let Some(reason) = &choice.blocked {
                        self.message = Some(format!("{} cannot be used: {reason}", choice.value));
                    } else {
                        let value = choice.value.clone();
                        self.message = None;
                        return self.set(select.item, &value);
                    }
                }
            }
            _ => {}
        }
        self.screen = Screen::Select(select);
        None
    }

    /// Stores a picked or typed value.
    fn set(&mut self, item: Item, value: &str) -> Option<Effect> {
        let config = &mut self.config;
        match item {
            Item::Disk => config.disk.device = Some(value.into()),
            Item::Profile => {
                config.packages.profile = Profile::ALL
                    .into_iter()
                    .find(|p| p.name() == value)
                    .unwrap_or_default();
            }
            Item::Gpu => {
                config.packages.gpu = Gpu::ALL
                    .into_iter()
                    .find(|g| g.name() == value)
                    .unwrap_or_default();
            }
            Item::Source => {
                config.packages.source = Source::ALL
                    .into_iter()
                    .find(|s| s.name() == value)
                    .unwrap_or_default();
            }
            Item::Shell => {
                config.user.shell = Shell::ALL
                    .into_iter()
                    .find(|s| s.name() == value)
                    .unwrap_or_default();
            }
            Item::Timezone => config.system.timezone = value.into(),
            Item::Locale => config.system.locale = value.into(),
            Item::Keymap => {
                config.system.keymap = value.into();
                // Passwords must be typed with the layout the new system will have.
                return Some(Effect::LoadKeymap(value.into()));
            }
            Item::Hostname => config.system.hostname = value.trim().into(),
            Item::Username => config.user.name = value.trim().into(),
            Item::Extra => {
                config.packages.extra = value.split_whitespace().map(str::to_string).collect();
            }
            _ => {}
        }
        None
    }

    fn input(&mut self, mut input: Input, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                // Encryption without a passphrase is no choice at all.
                if input.item == Item::Passphrase && self.passphrase.is_none() {
                    self.config.disk.encrypt = false;
                    self.config.disk.tpm2 = false;
                }
                self.message = None;
                return;
            }
            KeyCode::Backspace => {
                input.buffer.pop();
            }
            KeyCode::Char('u') if key.modifiers.ctrl => input.buffer.clear(),
            KeyCode::Char(c) if !key.modifiers.ctrl && !key.modifiers.alt => input.buffer.push(c),
            KeyCode::Enter if !input.secret => {
                self.message = None;
                // Keymaps typed by hand are applied by the caller of `set` only when listed.
                let _ = self.set(input.item, &input.buffer);
                return;
            }
            KeyCode::Enter => match input.first.take() {
                None if input.buffer.chars().count() < MIN_PASSWORD => {
                    self.message = Some("it cannot be empty".into());
                }
                None => input.first = Some(std::mem::take(&mut input.buffer)),
                Some(first) if first == input.buffer => {
                    let secret = Some(Secret::new(first));
                    if input.item == Item::Passphrase {
                        self.passphrase = secret;
                    } else {
                        self.password = secret;
                    }
                    self.message = None;
                    return;
                }
                Some(_) => {
                    self.message = Some("the two entries differ, type it again".into());
                    input.buffer.clear();
                }
            },
            _ => {}
        }
        self.screen = Screen::Input(input);
    }

    fn begin_review(&mut self) {
        if let Some(problem) = self.problems().first() {
            self.message = Some(problem.clone());
        } else {
            self.screen = Screen::Review {
                typed: String::new(),
            };
        }
    }

    fn review(&mut self, mut typed: String, code: KeyCode) -> Option<Effect> {
        match code {
            KeyCode::Esc => return None,
            KeyCode::Backspace => {
                typed.pop();
            }
            KeyCode::Char(c) => typed.push(c),
            KeyCode::Enter => {
                if self.disk_name() == Some(typed.as_str()) {
                    self.message = None;
                    self.screen = Screen::Running(Progress::default());
                    return Some(Effect::Install);
                }
                self.message = Some("that is not the name of the disk".into());
            }
            _ => {}
        }
        self.screen = Screen::Review { typed };
        None
    }

    pub fn on_event(&mut self, event: Event) {
        if let Screen::Running(progress) = &mut self.screen {
            progress.apply(event);
        }
    }
}
