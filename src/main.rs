//! `crucible`: the installer on the USB stick.

use crucible::config::{Config, EMBEDDED_CONFIG};
use crucible::exec::{self, Event, Host};
use crucible::facts::{Facts, human_size};
use crucible::plan::{self, Action, Ids, Secrets};
use crucible::secret::{Secret, hash_password};
use crucible::{packages, tui};
use quench_args::{Parser, Subcommand};
use quench_cli::term::prompt_password;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// An opinionated Arch Linux installer. Without a command it opens the installer screens.
#[derive(Debug, Parser)]
#[command(name = "crucible", version)]
struct Cli {
    /// The configuration to start from [default: the one on the stick, if any]
    #[arg(short, long, global = true, value_name = "FILE")]
    config: Option<String>,
    /// Touch nothing: show what would happen
    #[arg(long, global = true)]
    dry_run: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Install from a configuration, without the screens
    Install {
        /// Erase the disk without asking
        #[arg(short, long)]
        yes: bool,
    },
    /// Print every step an installation would take
    Plan,
    /// Print the packages of an installation
    Packages {
        /// Every package any installation can need: the content of the stick
        #[arg(long)]
        all: bool,
    },
    /// Print what was found on this machine
    Probe,
    /// Print the configuration, with every setting
    Config,
}

fn load(cli: &Cli) -> Result<Config, String> {
    match &cli.config {
        Some(path) => Config::load(Path::new(path)),
        None if Path::new(EMBEDDED_CONFIG).exists() => Config::load(Path::new(EMBEDDED_CONFIG)),
        None => Ok(Config::default()),
    }
}

fn probe(dry_run: bool) -> Result<Facts, String> {
    let mut facts =
        Facts::probe().map_err(|error| format!("cannot look at the machine: {error}"))?;
    if dry_run {
        // Nothing gets written, so every disk may be picked.
        for disk in &mut facts.disks {
            disk.unusable = None;
        }
    }
    Ok(facts)
}

/// Whether the effective user is root.
fn is_root() -> bool {
    fs::read_to_string("/proc/self/status").is_ok_and(|status| {
        status
            .lines()
            .find_map(|line| line.strip_prefix("Uid:"))
            .and_then(|ids| ids.split_whitespace().nth(1))
            == Some("0")
    })
}

fn ask_twice(what: &str) -> Result<Secret, String> {
    let ask = |prompt: &str| prompt_password(prompt).map_err(|error| error.to_string());
    let first = ask(&format!("{what}: "))?;
    if first.is_empty() {
        return Err(format!("the {what} cannot be empty"));
    }
    if ask(&format!("{what} again: "))? != first {
        return Err("the two entries differ".into());
    }
    Ok(Secret::new(first))
}

/// The passwords of an unattended installation: from the configuration, or asked for.
fn secrets(config: &Config) -> Result<Secrets, String> {
    let password_hash = match &config.user.password_hash {
        Some(hash) => Some(hash.clone()),
        None => Some(hash_password(&ask_twice("user password")?).map_err(|e| e.to_string())?),
    };
    let passphrase = if !config.disk.encrypt {
        None
    } else if let Some(path) = &config.disk.passphrase_file {
        let text = fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
        Some(Secret::new(text.lines().next().unwrap_or_default()))
    } else {
        Some(ask_twice("disk passphrase")?)
    };
    Ok(Secrets {
        password_hash,
        passphrase,
    })
}

/// For plans nobody carries out: passwords are never shown, so any will do.
fn stand_ins() -> Secrets {
    Secrets {
        password_hash: Some("$6$hidden".into()),
        passphrase: Some(Secret::new("hidden")),
    }
}

fn list(problems: &[String]) -> String {
    format!("cannot install:\n  - {}", problems.join("\n  - "))
}

fn confirm(config: &Config, facts: &Facts) -> Result<(), String> {
    let disk = config
        .disk
        .device
        .as_ref()
        .and_then(|device| facts.disks.iter().find(|disk| &disk.path == device))
        .ok_or("no disk is selected")?;
    print!(
        "Everything on {} ({}) will be erased. Type {} to go on: ",
        disk.path,
        human_size(disk.size),
        disk.name
    );
    io::stdout().flush().map_err(|error| error.to_string())?;
    let mut answer = String::new();
    io::stdin()
        .read_line(&mut answer)
        .map_err(|error| error.to_string())?;
    if answer.trim() == disk.name {
        Ok(())
    } else {
        Err("not confirmed, nothing was changed".into())
    }
}

fn install(config: &Config, yes: bool, dry_run: bool) -> Result<(), String> {
    if !dry_run && !is_root() {
        return Err("installing needs root".into());
    }
    let facts = probe(dry_run)?;
    let problems = config.problems(&facts);
    if !problems.is_empty() {
        return Err(list(&problems));
    }
    // A dry run shows no passwords and needs none.
    let secrets = if dry_run {
        stand_ins()
    } else {
        secrets(config)?
    };
    let plan = plan::plan(config, &facts, &secrets, &Ids::random()).map_err(|p| list(&p))?;
    if !yes && !dry_run {
        confirm(config, &facts)?;
    }
    let mut log = if dry_run { None } else { exec::open_log().ok() };
    let mut show = |event: Event| {
        println!("{event}");
        if let Some(log) = &mut log {
            let _ = writeln!(log, "{event}");
        }
    };
    if dry_run {
        exec::execute(&plan, &mut exec::DryRun::default(), &mut show)?;
    } else {
        exec::execute(&plan, &mut Host, &mut show)?;
    }
    for note in &plan.notes {
        println!("note: {note}");
    }
    Ok(())
}

fn show_plan(config: &Config) -> Result<(), String> {
    let facts = probe(true)?;
    let plan = plan::plan(config, &facts, &stand_ins(), &Ids::random()).map_err(|p| list(&p))?;
    for (index, step) in plan.steps.iter().enumerate() {
        println!("{}. {}", index + 1, step.title);
        for action in &step.actions {
            println!("   {action}");
            if let Action::Write { contents, .. } = action {
                for line in contents.lines() {
                    println!("   | {line}");
                }
            }
        }
    }
    println!("Afterwards, also after a failure:");
    for cmd in &plan.teardown {
        println!("   {cmd}");
    }
    for note in &plan.notes {
        println!("note: {note}");
    }
    Ok(())
}

fn show_facts() -> Result<(), String> {
    let facts = probe(false)?;
    println!("UEFI: {}", facts.uefi);
    println!(
        "Secure Boot: enabled {}, setup mode {}",
        facts.secure_boot, facts.setup_mode
    );
    println!("TPM2: {}", facts.tpm2);
    println!("CPU: {:?}, RAM: {} MiB", facts.cpu, facts.ram_mib);
    let gpus: Vec<&str> = facts.gpus.iter().map(|gpu| gpu.name()).collect();
    println!("GPUs: {}", gpus.join(", "));
    println!("Package bundle: {:?}", facts.bundle.repo);
    println!("AUR bundle: {:?}", facts.bundle.aur);
    println!("Rust bundle: {:?}", facts.rust_bundle);
    println!("Disks:");
    for disk in &facts.disks {
        let note = disk
            .unusable
            .as_ref()
            .map_or_else(String::new, |reason| format!(" [{reason}]"));
        println!("  {}{note}", disk.describe());
    }
    Ok(())
}

fn dispatch(cli: &Cli) -> Result<(), String> {
    let config = load(cli)?;
    match &cli.command {
        None => {
            if !cli.dry_run && !is_root() {
                return Err("installing needs root (try --dry-run to look around)".into());
            }
            let facts = probe(cli.dry_run)?;
            let options = tui::Options {
                // The stick is read-only; /root of the live system lasts until the reboot.
                save_to: cli
                    .config
                    .as_ref()
                    .map_or_else(|| PathBuf::from("crucible.toml"), PathBuf::from),
                dry_run: cli.dry_run,
            };
            tui::run(config, facts, &options).map_err(|error| error.to_string())
        }
        Some(Command::Install { yes }) => install(&config, *yes, cli.dry_run),
        Some(Command::Plan) => show_plan(&config),
        Some(Command::Packages { all }) => {
            let names = if *all {
                packages::everything(&config.packages.extra)
            } else {
                packages::selection(&config, &probe(true)?)
            };
            for name in names {
                println!("{name}");
            }
            Ok(())
        }
        Some(Command::Probe) => show_facts(),
        Some(Command::Config) => {
            print!("{}", config.to_toml()?);
            Ok(())
        }
    }
}

fn main() -> ExitCode {
    match dispatch(&Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("crucible: {error}");
            ExitCode::FAILURE
        }
    }
}
