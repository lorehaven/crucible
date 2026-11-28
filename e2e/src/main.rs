//! `crucible-e2e`: makes the stick and runs the scenarios in virtual machines.

use crucible_e2e::host::{self, Paths};
use crucible_e2e::report::{Report, summary};
use crucible_e2e::{scenarios, stick};
use quench_args::{Parser, Subcommand};
use quench_core::{Context, Result, bail};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// End-to-end tests of Crucible in virtual machines. No root needed.
#[derive(Debug, Parser)]
#[command(name = "crucible-e2e", version)]
struct Cli {
    /// Where downloads, the stick and the runs go [default: ~/.cache/crucible-e2e]
    #[arg(long, global = true, value_name = "DIR")]
    work: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Make the stick if needed, then run scenarios (all of them when none is named)
    Run {
        scenarios: Vec<String>,
        /// Make the stick again even if nothing changed
        #[arg(long)]
        rebuild: bool,
        /// Keep the disks of scenarios that passed
        #[arg(long)]
        keep_disks: bool,
    },
    /// Only make the stick
    Stick {
        #[arg(long)]
        rebuild: bool,
    },
    /// List the scenarios
    List,
    /// Remove the runs; with --all also the stick and the downloads
    Clean {
        #[arg(long)]
        all: bool,
    },
}

fn paths(work: Option<&str>) -> Result<Paths> {
    let project = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .context("the crate has no parent directory")?
        .to_path_buf();
    let from_env = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let work = work
        .map(PathBuf::from)
        .or_else(|| from_env("CRUCIBLE_E2E_DIR").map(PathBuf::from))
        .or_else(|| from_env("XDG_CACHE_HOME").map(|d| PathBuf::from(d).join("crucible-e2e")))
        .or_else(|| from_env("HOME").map(|d| PathBuf::from(d).join(".cache/crucible-e2e")))
        .context("no work directory: pass --work")?;
    let work = std::path::absolute(work)?;
    Ok(Paths { project, work })
}

/// One run at a time may use a work directory.
fn lock(paths: &Paths) -> Result<File> {
    fs::create_dir_all(&paths.work)?;
    let file = File::create(paths.work.join("lock"))?;
    if file.try_lock().is_err() {
        bail!("another run is using {}", paths.work.display());
    }
    Ok(file)
}

/// Prints and saves the summary. Whether everything passed.
fn conclude(paths: &Paths, reports: &[Report]) -> Result<bool> {
    if reports.is_empty() {
        return Ok(true);
    }
    let table = summary(reports);
    println!("\n{table}");
    fs::create_dir_all(paths.runs())?;
    fs::write(paths.runs().join("summary.txt"), &table)?;
    println!("logs and screenshots: {}", paths.runs().display());
    Ok(reports.iter().all(Report::succeeded))
}

fn dispatch(cli: Cli) -> Result<bool> {
    let paths = paths(cli.work.as_deref())?;
    match cli.command {
        Command::List => {
            for scenario in scenarios::ALL {
                println!("{:<12}{}", scenario.name, scenario.summary);
            }
            Ok(true)
        }
        Command::Clean { all } => {
            let _lock = lock(&paths)?;
            let target = if all {
                paths.work.clone()
            } else {
                paths.runs()
            };
            if all {
                // Files taken out of the base ISO are read-only.
                let boot = paths.builder().join("boot");
                if boot.is_dir() {
                    host::run(
                        std::process::Command::new("chmod")
                            .args(["-R", "u+w"])
                            .arg(boot),
                    )?;
                }
            }
            if target.is_dir() {
                fs::remove_dir_all(&target)?;
            }
            println!("removed {}", target.display());
            Ok(true)
        }
        Command::Stick { rebuild } => {
            host::require()?;
            let _lock = lock(&paths)?;
            let reports: Vec<Report> = stick::ensure(&paths, rebuild)?.into_iter().collect();
            conclude(&paths, &reports)
        }
        Command::Run {
            scenarios: names,
            rebuild,
            keep_disks,
        } => {
            // A misspelt name must not cost a build.
            let chosen = scenarios::pick(&names)?;
            host::require()?;
            let _lock = lock(&paths)?;
            let mut reports: Vec<Report> = stick::ensure(&paths, rebuild)?.into_iter().collect();
            if reports.iter().all(Report::succeeded) {
                for scenario in chosen {
                    reports.push(scenarios::run(&paths, scenario, keep_disks));
                }
            }
            conclude(&paths, &reports)
        }
    }
}

fn main() -> ExitCode {
    match dispatch(Cli::parse()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("crucible-e2e: {error:?}");
            ExitCode::from(2)
        }
    }
}
