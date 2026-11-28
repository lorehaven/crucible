//! Drawing the screens as lines of styled text. Only characters of the Linux console font are used.

use super::app::{App, Input, Item, Progress, Screen, Select};
use crate::facts::{Cpu, human_size};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Style {
    #[default]
    Plain,
    Title,
    Dim,
    Selected,
    Good,
    Bad,
    Warn,
}

impl Style {
    const fn code(self) -> &'static str {
        match self {
            Self::Plain => "",
            Self::Title => "\x1b[1;36m",
            Self::Dim => "\x1b[2m",
            Self::Selected => "\x1b[7m",
            Self::Good => "\x1b[32m",
            Self::Bad => "\x1b[1;31m",
            Self::Warn => "\x1b[33m",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Line {
    pub text: String,
    pub style: Style,
}

impl Line {
    fn new(text: impl Into<String>, style: Style) -> Self {
        Self {
            text: text.into(),
            style,
        }
    }

    fn plain(text: impl Into<String>) -> Self {
        Self::new(text, Style::Plain)
    }

    /// The line with its escape codes, cut to `width` columns.
    #[must_use]
    pub fn render(&self, width: usize) -> String {
        let text: String = self.text.chars().take(width).collect();
        let code = self.style.code();
        if code.is_empty() {
            text
        } else {
            format!("{code}{text}\x1b[0m")
        }
    }
}

/// The part of a list of `count` entries to show in `room` rows so that `cursor` is in sight.
#[must_use]
pub fn window(count: usize, cursor: usize, room: usize) -> std::ops::Range<usize> {
    if count <= room {
        return 0..count;
    }
    let start = cursor.saturating_sub(room / 2).min(count - room);
    start..start + room
}

/// Splits `text` into lines of at most `width` characters, at spaces where possible.
#[must_use]
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        if paragraph.chars().count() <= width {
            lines.push(paragraph.to_string());
            continue;
        }
        let mut line = String::new();
        for word in paragraph.split(' ') {
            if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > width {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
            while line.chars().count() > width {
                let rest = line.chars().skip(width).collect();
                lines.push(line.chars().take(width).collect());
                line = rest;
            }
        }
        lines.push(line);
    }
    lines
}

/// Puts short entries side by side when the list is too long for `space` rows.
#[must_use]
pub fn columns(entries: &[String], width: usize, space: usize) -> Vec<String> {
    let half = width / 2;
    if entries.len() <= space {
        return entries.to_vec();
    }
    let mut lines = Vec::new();
    let mut open: Option<&String> = None;
    for entry in entries {
        if entry.chars().count() >= half {
            lines.push(entry.clone());
        } else if let Some(left) = open.take() {
            lines.push(format!("{left:<half$}{entry}"));
        } else {
            open = Some(entry);
        }
    }
    lines.extend(open.cloned());
    lines
}

fn header(app: &App, width: usize) -> Vec<Line> {
    let cpu = match app.facts.cpu {
        Cpu::Amd => "AMD",
        Cpu::Intel => "Intel",
        Cpu::Other => "x86-64",
    };
    let title = if app.dry_run {
        format!(" Crucible - DRY RUN, nothing is written | {cpu}")
    } else {
        format!(
            " Crucible - Arch Linux installer   {} | {cpu} | {} RAM",
            if app.facts.uefi { "UEFI" } else { "BIOS" },
            human_size(app.facts.ram_mib * 1024 * 1024),
        )
    };
    vec![
        Line::new(title, Style::Title),
        Line::new("─".repeat(width), Style::Dim),
    ]
}

/// The whole screen, `height` lines or fewer.
#[must_use]
pub fn draw(app: &App, width: u16, height: u16) -> Vec<Line> {
    let width = usize::from(width);
    let height = usize::from(height);
    let mut lines = header(app, width);
    // Rows left between the header and the two lines at the bottom.
    let room = height.saturating_sub(lines.len() + 3).max(1);
    let (body, help) = match &app.screen {
        Screen::Menu => (
            menu(app, room),
            "Up/Down move  Enter change  s save configuration  q quit",
        ),
        Screen::Select(select) => (list(select, room), "type to filter  Enter pick  Esc back"),
        Screen::Input(input) => (editor(input), "Enter accept  Ctrl-U clear  Esc back"),
        Screen::Review { typed } => (
            review(app, typed, width, room),
            "Enter start  Esc back to the settings",
        ),
        Screen::Running(progress) => {
            let help = match progress.result {
                None => "installing, do not remove the stick",
                Some(Ok(())) => "r reboot  q quit to the shell",
                Some(Err(_)) => "Esc back to the settings  q quit to the shell",
            };
            (running(app, progress, width, room), help)
        }
    };
    lines.extend(body.into_iter().take(room));
    while lines.len() + 3 < height {
        lines.push(Line::default());
    }
    lines.push(Line::new("─".repeat(width), Style::Dim));
    lines.push(app.message.as_ref().map_or_else(Line::default, |message| {
        Line::new(format!(" {message}"), Style::Warn)
    }));
    lines.push(Line::new(format!(" {help}"), Style::Dim));
    lines.truncate(height);
    lines
}

fn menu(app: &App, room: usize) -> Vec<Line> {
    let items = app.items();
    let cursor = app.cursor.min(items.len() - 1);
    window(items.len(), cursor, room)
        .map(|index| {
            let item = items[index];
            let mark = if index == cursor { ">" } else { " " };
            let ready = app.problems().is_empty();
            let (text, mut style) = if item == Item::Install {
                let text = if ready {
                    format!("{mark} [ Install ]")
                } else {
                    format!(
                        "{mark} [ Install ]  {} to settle first",
                        app.problems().len()
                    )
                };
                (text, if ready { Style::Good } else { Style::Dim })
            } else {
                (
                    format!("{mark} {:<16}{}", item.label(), app.value(item)),
                    Style::Plain,
                )
            };
            if index == cursor {
                style = Style::Selected;
            }
            Line::new(text, style)
        })
        .collect()
}

fn list(select: &Select, room: usize) -> Vec<Line> {
    let mut lines = vec![Line::new(
        format!(" {}: {}_", select.item.label(), select.filter),
        Style::Title,
    )];
    let shown = select.shown();
    if shown.is_empty() {
        lines.push(Line::new("  nothing matches", Style::Dim));
    }
    for index in window(shown.len(), select.cursor, room.saturating_sub(1)) {
        let choice = shown[index];
        let selected = index == select.cursor;
        let mark = if selected { ">" } else { " " };
        let note = choice
            .blocked
            .as_ref()
            .map_or_else(String::new, |reason| format!("  [{reason}]"));
        let style = if selected {
            Style::Selected
        } else if choice.blocked.is_some() {
            Style::Dim
        } else {
            Style::Plain
        };
        lines.push(Line::new(format!("{mark} {}{note}", choice.label), style));
    }
    lines
}

fn editor(input: &Input) -> Vec<Line> {
    let value = if input.secret {
        "*".repeat(input.buffer.chars().count())
    } else {
        input.buffer.clone()
    };
    let prompt = if input.first.is_some() {
        format!(" {} again", input.item.label())
    } else {
        format!(" {}", input.item.label())
    };
    vec![
        Line::default(),
        Line::new(prompt, Style::Title),
        Line::plain(format!(" {value}_")),
    ]
}

fn review(app: &App, typed: &str, width: usize, room: usize) -> Vec<Line> {
    let name = app.disk_name().unwrap_or_default().to_string();
    let mut warning = vec![
        Line::new(
            format!(" Everything on {} will be erased.", app.value(Item::Disk)),
            Style::Bad,
        ),
        Line::plain(format!(" Type {name} to confirm: {typed}_")),
    ];
    let settings: Vec<String> = app
        .items()
        .into_iter()
        .filter(|item| !matches!(item, Item::Install | Item::Disk))
        .map(|item| format!(" {:<16}{}", item.label(), app.value(item)))
        .collect();
    let space = room.saturating_sub(warning.len() + 1);
    let mut summary: Vec<Line> = columns(&settings, width, space)
        .into_iter()
        .flat_map(|text| wrap(&text, width))
        .map(Line::plain)
        .collect();
    // The confirmation stays visible on a short screen.
    summary.truncate(space);
    summary.push(Line::default());
    summary.append(&mut warning);
    summary
}

fn running(app: &App, progress: &Progress, width: usize, room: usize) -> Vec<Line> {
    let bar = width.saturating_sub(10).clamp(10, 60);
    let filled = bar * usize::from(progress.percent) / 100;
    let mut lines = vec![Line::new(
        format!(
            " [{}{}] {:>3}%",
            "#".repeat(filled),
            ".".repeat(bar - filled),
            progress.percent
        ),
        Style::Title,
    )];
    let current = progress.steps.len();
    match &progress.result {
        None => {
            if let Some(title) = progress.steps.last() {
                lines.push(Line::plain(format!(
                    " Step {current}/{}: {title}",
                    progress.total
                )));
            }
        }
        Some(Ok(())) => {
            lines.push(Line::new(
                if app.dry_run {
                    " Dry run finished."
                } else {
                    " Installed. Remove the stick and reboot."
                },
                Style::Good,
            ));
            for note in app.notes.iter().chain(&progress.warnings) {
                for text in wrap(&format!("* {note}"), width.saturating_sub(2)) {
                    lines.push(Line::new(format!(" {text}"), Style::Warn));
                }
            }
        }
        Some(Err(error)) => {
            lines.push(Line::new(" The installation failed.", Style::Bad));
            for text in wrap(error, width.saturating_sub(2)) {
                lines.push(Line::new(format!(" {text}"), Style::Bad));
            }
            lines.push(Line::plain(format!(" Log: {}", crate::plan::LOG)));
        }
    }
    lines.push(Line::default());
    let tail = room.saturating_sub(lines.len());
    let skip = progress.output.len().saturating_sub(tail);
    lines.extend(
        progress
            .output
            .iter()
            .skip(skip)
            .map(|line| Line::new(format!(" {line}"), Style::Dim)),
    );
    lines
}
