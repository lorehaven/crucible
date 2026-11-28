//! A root shell on a serial line of a guest, one command at a time.

use crate::vm::Channel;
use quench_core::{Context, Result, bail};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub status: i32,
    pub text: String,
}

/// Terminal escape sequences and carriage returns taken out.
#[must_use]
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('\x40'..='\x7e').contains(&c) {
                            break;
                        }
                    }
                }
                // An operating system command ends with BEL or ESC \.
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// The output and exit status before the marker line `<<mark:status>>`.
#[must_use]
pub fn parse_marked(text: &str, mark: &str) -> Option<Output> {
    let start = format!("<<{mark}:");
    let at = text.find(&start)?;
    let rest = &text[at + start.len()..];
    let (status, _) = rest.split_once(">>")?;
    Some(Output {
        status: status.parse().ok()?,
        text: plain(&text[..at]).trim().to_string(),
    })
}

#[derive(Debug, Default)]
pub struct Shell {
    commands: u32,
}

impl Shell {
    /// Logs in as `root`, who has no password on the live systems, and quietens the shell.
    pub fn login(channel: &mut Channel, timeout: Duration) -> Result<Self> {
        let started = Instant::now();
        let from = channel.position();
        loop {
            if channel
                .wait_for(from, "login:", Duration::from_secs(3))
                .is_ok()
            {
                break;
            }
            if started.elapsed() > timeout {
                bail!("no login prompt after {} s", timeout.as_secs());
            }
            // A prompt printed before we listened shows again.
            channel.send("\n")?;
        }
        let second = Duration::from_secs(1);
        let limit = Duration::from_secs(20);
        channel.settle(second, limit);
        channel.send("root\n")?;
        channel.settle(second * 2, limit);
        channel.send("exec bash --norc --noprofile\n")?;
        channel.settle(second, limit);
        channel.send(
            "stty -echo cols 200; PS1= PS2=; export LANG=C.UTF-8; \
             bind 'set enable-bracketed-paste off'\n",
        )?;
        channel.settle(second, limit);
        let mut shell = Self::default();
        shell
            .run(channel, "true", limit)
            .context("the shell does not answer")?;
        Ok(shell)
    }

    /// Runs `command` in a subshell with no input.
    pub fn run(
        &mut self,
        channel: &mut Channel,
        command: &str,
        timeout: Duration,
    ) -> Result<Output> {
        self.commands += 1;
        let mark = format!("e2e{}", self.commands);
        let from = channel.position();
        channel.send(&format!(
            "(\n{command}\n) </dev/null 2>&1; printf '\\n<<%s:%d>>\\n' {mark} $?\n"
        ))?;
        channel
            .wait(from, timeout, |text| parse_marked(text, &mark))
            .with_context(|| format!("running: {command}"))
    }

    /// [`run`](Self::run), where anything but success is an error.
    pub fn expect(
        &mut self,
        channel: &mut Channel,
        command: &str,
        timeout: Duration,
    ) -> Result<String> {
        let output = self.run(channel, command, timeout)?;
        if output.status != 0 {
            bail!("'{command}' ended with {}:\n{}", output.status, output.text);
        }
        Ok(output.text)
    }
}
