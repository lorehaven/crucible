//! What was checked and how it went.

use crucible::exec::elapsed;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct Report {
    pub name: String,
    pub passed: usize,
    pub failures: Vec<String>,
    /// Measurements worth keeping.
    pub notes: Vec<String>,
    /// Whether results are shown as they come.
    shown: bool,
    started: Instant,
    pub took: Duration,
}

impl Report {
    #[must_use]
    pub fn new(name: &str) -> Self {
        println!("\n== {name}");
        Self {
            shown: true,
            ..Self::silent(name)
        }
    }

    /// A report that prints nothing by itself.
    #[must_use]
    pub fn silent(name: &str) -> Self {
        Self {
            shown: false,
            name: name.into(),
            passed: 0,
            failures: Vec::new(),
            notes: Vec::new(),
            started: Instant::now(),
            took: Duration::ZERO,
        }
    }

    fn say(&self, line: &str) {
        if self.shown {
            println!("{line}");
        }
    }

    /// Records one check. `detail` is shown when it fails.
    pub fn check(&mut self, what: &str, holds: bool, detail: &str) -> bool {
        if holds {
            self.passed += 1;
            self.say(&format!("  ok    {what}"));
        } else {
            let detail = detail.trim().replace('\n', "\n        ");
            self.say(&format!("  FAIL  {what}\n        {detail}"));
            self.failures.push(format!("{what}: {detail}"));
        }
        holds
    }

    /// Checks that `text` holds `needle`.
    pub fn contains(&mut self, what: &str, text: &str, needle: &str) -> bool {
        let detail = format!("expected '{needle}' in:\n{text}");
        self.check(what, text.contains(needle), &detail)
    }

    pub fn equals(&mut self, what: &str, found: &str, expected: &str) -> bool {
        let detail = format!("expected '{expected}', found '{found}'");
        self.check(what, found.trim() == expected, &detail)
    }

    pub fn step(&self, what: &str) {
        self.say(&format!(
            "  ..    {what} ({})",
            elapsed(self.started.elapsed())
        ));
    }

    pub fn note(&mut self, note: String) {
        self.say(&format!("  note  {note}"));
        self.notes.push(note);
    }

    /// Something stopped the scenario before its end.
    pub fn abort(&mut self, error: &str) {
        self.check("the scenario runs to its end", false, error);
    }

    pub fn finish(&mut self) {
        self.took = self.started.elapsed();
    }

    #[must_use]
    pub const fn succeeded(&self) -> bool {
        self.failures.is_empty() && self.passed > 0
    }
}

/// The table at the end of a run.
#[must_use]
pub fn summary(reports: &[Report]) -> String {
    let mut text = format!(
        "{:<14}{:<8}{:<10}{}\n",
        "scenario", "result", "checks", "time"
    );
    for report in reports {
        let result = if report.succeeded() { "pass" } else { "FAIL" };
        let checks = format!(
            "{}/{}",
            report.passed,
            report.passed + report.failures.len()
        );
        let _ = writeln!(
            text,
            "{:<14}{result:<8}{checks:<10}{}",
            report.name,
            elapsed(report.took)
        );
    }
    for report in reports {
        for note in &report.notes {
            let _ = writeln!(text, "note    {}: {note}", report.name);
        }
        // The details were shown as they happened.
        for failure in &report.failures {
            let first = failure.lines().next().unwrap_or_default();
            let _ = writeln!(text, "FAIL    {}: {first}", report.name);
        }
    }
    text
}
