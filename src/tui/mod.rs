//! The terminal front end: [`app`] holds the state, [`view`] draws it, and this module connects
//! both to the keyboard, the screen and the installation running in the background.

pub mod app;
pub mod view;

use crate::config::Config;
use crate::exec::{self, DryRun, Event, Host, Machine};
use crate::facts::Facts;
use crate::plan::{self, Ids, Plan, Secrets};
use crate::secret::hash_password;
use app::{App, Effect, Screen};
use quench_cli::keys::Keys;
use quench_cli::term::{
    CLEAR_ALL, ENTER_ALTERNATE_SCREEN, HIDE_CURSOR, LEAVE_ALTERNATE_SCREEN, SHOW_CURSOR, move_to,
    size,
};
use quench_cli::tty::RawMode;
use std::fmt::Write as _;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(100);

#[derive(Debug, Clone)]
pub struct Options {
    /// Where `s` saves the configuration.
    pub save_to: PathBuf,
    pub dry_run: bool,
}

/// The alternate screen, left again when dropped, also on a panic.
struct FullScreen;

impl FullScreen {
    fn enter() -> io::Result<Self> {
        let mut out = io::stdout();
        write!(out, "{ENTER_ALTERNATE_SCREEN}{HIDE_CURSOR}{CLEAR_ALL}")?;
        out.flush()?;
        Ok(Self)
    }
}

impl Drop for FullScreen {
    fn drop(&mut self) {
        let mut out = io::stdout();
        // Nothing to do when the terminal is gone.
        let _ = write!(out, "{SHOW_CURSOR}{LEAVE_ALTERNATE_SCREEN}");
        let _ = out.flush();
    }
}

/// Runs a program whose failure does not matter and whose output must not reach the screen.
fn quietly(program: &str, args: &[&str]) {
    let _ = Command::new(program)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn render(app: &App, (width, height): (u16, u16)) -> String {
    let mut frame = String::new();
    let lines = view::draw(app, width, height);
    // The last column is left free, so that no line wraps.
    let columns = usize::from(width.saturating_sub(1));
    for row in 0..height {
        let text = lines
            .get(usize::from(row))
            .map_or_else(String::new, |line| line.render(columns));
        let _ = write!(frame, "{}{text}\x1b[K", move_to(0, row));
    }
    frame
}

/// Plans the installation the screens describe.
fn prepare(app: &App) -> Result<Plan, String> {
    let password_hash = app
        .password
        .as_ref()
        .map(hash_password)
        .transpose()
        .map_err(|error| error.to_string())?;
    let secrets = Secrets {
        password_hash,
        passphrase: app.passphrase.clone(),
    };
    plan::plan(&app.config, &app.facts, &secrets, &Ids::random())
        .map_err(|problems| problems.join("; "))
}

fn start(plan: Plan, dry_run: bool) -> Receiver<Event> {
    let (sender, events) = mpsc::channel();
    thread::spawn(move || {
        if dry_run {
            let mut machine = DryRun {
                pause: Duration::from_millis(40),
            };
            run_logged(&plan, &mut machine, None, &sender);
        } else {
            let log = exec::open_log().ok();
            run_logged(&plan, &mut Host, log, &sender);
        }
    });
    events
}

fn run_logged(
    plan: &Plan,
    machine: &mut impl Machine,
    mut log: Option<std::fs::File>,
    sender: &mpsc::Sender<Event>,
) {
    let _ = exec::execute(plan, machine, &mut |event| {
        if let Some(log) = &mut log {
            let _ = writeln!(log, "{event}");
        }
        // The screens stay until the end; a send cannot fail before that.
        let _ = sender.send(event);
    });
}

fn save(app: &App, options: &Options) -> String {
    // The passwords typed on the screens are not part of the configuration.
    let saved = app
        .config
        .to_toml()
        .and_then(|text| std::fs::write(&options.save_to, text).map_err(|error| error.to_string()));
    match saved {
        Ok(()) => format!("saved to {}", options.save_to.display()),
        Err(error) => format!("not saved: {error}"),
    }
}

/// Shows the installer until the user leaves it.
pub fn run(config: Config, facts: Facts, options: &Options) -> io::Result<()> {
    let _raw =
        RawMode::enable(0)?.ok_or_else(|| io::Error::other("the installer needs a terminal"))?;
    if !options.dry_run {
        // Kernel messages would draw over the screens.
        quietly("dmesg", &["--console-level", "1"]);
        if config.system.keymap != "us" {
            quietly("loadkeys", &[&config.system.keymap]);
        }
    }
    let _screen = FullScreen::enter()?;
    let mut app = App::new(config, facts, options.dry_run);
    let mut keys = Keys::stdin();
    let mut events: Option<Receiver<Event>> = None;
    let mut dimensions = size().unwrap_or((80, 25));
    let mut measured = Instant::now();
    let mut shown = String::new();
    loop {
        if let Some(receiver) = &events {
            loop {
                match receiver.try_recv() {
                    Ok(event) => app.on_event(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        if let Screen::Running(progress) = &app.screen
                            && progress.result.is_none()
                        {
                            app.on_event(Event::Finished(Err("the installation stopped".into())));
                        }
                        events = None;
                        break;
                    }
                }
            }
        }
        if measured.elapsed() > Duration::from_secs(1) {
            dimensions = size().unwrap_or(dimensions);
            measured = Instant::now();
        }
        let frame = render(&app, dimensions);
        if frame != shown {
            let mut out = io::stdout().lock();
            out.write_all(frame.as_bytes())?;
            out.flush()?;
            shown = frame;
        }
        if !keys.poll(TICK)? {
            continue;
        }
        match app.handle(keys.read()?) {
            None => {}
            Some(Effect::Quit) => return Ok(()),
            Some(Effect::LoadKeymap(keymap)) => {
                if !options.dry_run {
                    quietly("loadkeys", &[&keymap]);
                }
            }
            Some(Effect::Save) => app.message = Some(save(&app, options)),
            Some(Effect::Install) => match prepare(&app) {
                Ok(plan) => {
                    app.notes.clone_from(&plan.notes);
                    events = Some(start(plan, options.dry_run));
                }
                Err(error) => {
                    app.screen = Screen::Menu;
                    app.message = Some(error);
                }
            },
            Some(Effect::Reboot) => {
                if !options.dry_run {
                    quietly("systemctl", &["reboot"]);
                }
                return Ok(());
            }
        }
    }
}
