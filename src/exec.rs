//! Carrying out a plan.

use crate::plan::{Action, Cmd, LOG, OnFailure, Plan};
use std::fmt;
use std::fs;
use std::io::{self, BufReader, Read, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// What happens during an execution, for whoever shows or logs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Step {
        index: usize,
        total: usize,
        title: String,
        /// Progress of the whole plan when the step starts and ends, in percent.
        from: u8,
        to: u8,
    },
    /// The action about to be carried out.
    Action(String),
    /// A line a program printed.
    Output(String),
    Warning(String),
    /// The end: `Err` names the step and why it failed.
    Finished(Result<(), String>),
}

impl fmt::Display for Event {
    /// The line of the log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Step {
                index,
                total,
                title,
                ..
            } => write!(f, "== [{}/{total}] {title}", index + 1),
            Self::Action(action) => write!(f, "$ {action}"),
            Self::Output(line) => f.write_str(line),
            Self::Warning(warning) => write!(f, "warning: {warning}"),
            Self::Finished(Ok(())) => f.write_str("== finished"),
            Self::Finished(Err(error)) => write!(f, "== failed: {error}"),
        }
    }
}

/// The log of a real installation, started afresh.
pub fn open_log() -> io::Result<fs::File> {
    fs::File::create(LOG)
}

/// The effects a plan has on the machine.
pub trait Machine {
    /// Runs a program, handing each output line to `line`. An unsuccessful exit is an error.
    fn run(&mut self, cmd: &Cmd, line: &mut dyn FnMut(String)) -> io::Result<()>;
    fn write(&mut self, path: &str, contents: &str, mode: u32) -> io::Result<()>;
    fn link(&mut self, target: &str, path: &str) -> io::Result<()>;
}

/// The machine the installer runs on.
#[derive(Debug, Clone, Copy, Default)]
pub struct Host;

impl Machine for Host {
    fn run(&mut self, cmd: &Cmd, line: &mut dyn FnMut(String)) -> io::Result<()> {
        // One pipe for both streams keeps their lines in order.
        let (reader, writer) = io::pipe()?;
        let mut child = {
            let mut command = Command::new(&cmd.program);
            command
                .args(&cmd.args)
                .env("LC_ALL", "C.UTF-8")
                .stdin(if cmd.stdin.is_some() {
                    Stdio::piped()
                } else {
                    // Nothing may stop to ask a question.
                    Stdio::null()
                })
                .stdout(writer.try_clone()?)
                .stderr(writer);
            // The command holds the write ends until it is dropped.
            command.spawn()?
        };
        let feeder = child
            .stdin
            .take()
            .zip(cmd.stdin.clone())
            .map(|(mut pipe, input)| {
                thread::spawn(move || pipe.write_all(input.expose().as_bytes()))
            });
        read_lines(reader, line)?;
        let status = child.wait()?;
        if let Some(feeder) = feeder {
            // A program that exits without reading its input breaks the pipe; its status tells.
            let _ = feeder.join();
        }
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(status.to_string()))
        }
    }

    fn write(&mut self, path: &str, contents: &str, mode: u32) -> io::Result<()> {
        let path = Path::new(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, contents)?;
        // FAT refuses mode changes; there the mount options decide.
        match fs::set_permissions(path, fs::Permissions::from_mode(mode)) {
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Ok(()),
            result => result,
        }
    }

    fn link(&mut self, target: &str, path: &str) -> io::Result<()> {
        match fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        symlink(target, path)
    }
}

/// Touches nothing; for showing what an installation would do.
#[derive(Debug, Clone, Copy, Default)]
pub struct DryRun {
    /// Spent on every program, so that progress can be watched.
    pub pause: Duration,
}

impl Machine for DryRun {
    fn run(&mut self, _cmd: &Cmd, _line: &mut dyn FnMut(String)) -> io::Result<()> {
        thread::sleep(self.pause);
        Ok(())
    }

    fn write(&mut self, _path: &str, _contents: &str, _mode: u32) -> io::Result<()> {
        Ok(())
    }

    fn link(&mut self, _target: &str, _path: &str) -> io::Result<()> {
        Ok(())
    }
}

/// Splits output at newlines and carriage returns (progress bars), dropping escape sequences.
pub fn read_lines(reader: impl Read, line: &mut dyn FnMut(String)) -> io::Result<()> {
    let mut pending = Vec::new();
    let mut flush = |bytes: &mut Vec<u8>| {
        let text = clean(&String::from_utf8_lossy(bytes));
        if !text.is_empty() {
            line(text);
        }
        bytes.clear();
    };
    for byte in BufReader::new(reader).bytes() {
        match byte? {
            b'\n' | b'\r' => flush(&mut pending),
            byte => pending.push(byte),
        }
    }
    flush(&mut pending);
    Ok(())
}

/// Text safe to put on a screen: no escape sequences or other control characters.
#[must_use]
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => {
                if chars.next() == Some('[') {
                    for c in chars.by_ref() {
                        if ('\x40'..='\x7e').contains(&c) {
                            break;
                        }
                    }
                }
            }
            '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.trim_end().to_string()
}

fn perform(
    machine: &mut impl Machine,
    action: &Action,
    events: &mut dyn FnMut(Event),
) -> Result<(), String> {
    events(Event::Action(action.to_string()));
    let result = match action {
        Action::Run(cmd) => {
            let mut last = String::new();
            let result = machine.run(cmd, &mut |line| {
                last.clone_from(&line);
                events(Event::Output(line));
            });
            let Err(error) = result else {
                return Ok(());
            };
            match cmd.on_failure {
                OnFailure::Ignore => return Ok(()),
                OnFailure::Warn => {
                    events(Event::Warning(format!(
                        "{} failed ({error}), going on",
                        cmd.program
                    )));
                    return Ok(());
                }
                OnFailure::Stop => {
                    let said = if last.is_empty() {
                        String::new()
                    } else {
                        format!(": {last}")
                    };
                    return Err(format!("{cmd}\n{error}{said}"));
                }
            }
        }
        Action::Write {
            path,
            contents,
            mode,
        } => machine.write(path, contents, *mode),
        Action::Link { target, path } => machine.link(target, path),
    };
    result.map_err(|error| format!("{action}\n{error}"))
}

/// `4.2 s`, `3 min 07 s`
#[must_use]
pub fn elapsed(time: Duration) -> String {
    let seconds = time.as_secs();
    if seconds < 60 {
        format!("{seconds}.{} s", time.subsec_millis() / 100)
    } else {
        format!("{} min {:02} s", seconds / 60, seconds % 60)
    }
}

fn steps(
    plan: &Plan,
    machine: &mut impl Machine,
    events: &mut dyn FnMut(Event),
) -> Result<(), String> {
    let all: u32 = plan.steps.iter().map(|step| step.weight).sum();
    let percent = |done: u32| u8::try_from(done * 100 / all.max(1)).unwrap_or(100);
    let mut done = 0;
    let started = Instant::now();
    for (index, step) in plan.steps.iter().enumerate() {
        let step_started = Instant::now();
        events(Event::Step {
            index,
            total: plan.steps.len(),
            title: step.title.clone(),
            from: percent(done),
            to: percent(done + step.weight),
        });
        for action in &step.actions {
            perform(machine, action, events).map_err(|error| format!("{}: {error}", step.title))?;
        }
        done += step.weight;
        events(Event::Output(format!(
            "{} took {}, {} so far",
            step.title,
            elapsed(step_started.elapsed()),
            elapsed(started.elapsed())
        )));
    }
    Ok(())
}

/// Runs the steps in order, stopping at the first failure, and then always the teardown.
pub fn execute(
    plan: &Plan,
    machine: &mut impl Machine,
    events: &mut dyn FnMut(Event),
) -> Result<(), String> {
    let result = steps(plan, machine, events);
    for cmd in &plan.teardown {
        // Teardown commands may fail, so this cannot.
        let _ = perform(machine, &Action::Run(cmd.clone()), events);
    }
    events(Event::Finished(result.clone()));
    result
}
