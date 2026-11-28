//! Commands on an installed system, over SSH with the tests' key.

use crate::shell::Output;
use quench_core::{Context, Result, bail};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// A word for a POSIX shell.
#[must_use]
pub fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

#[derive(Debug, Clone)]
pub struct Ssh {
    pub key: PathBuf,
    pub port: u16,
    pub user: String,
    /// For `sudo`.
    pub password: String,
}

impl Ssh {
    /// Runs a script in a login bash.
    pub fn run(&self, script: &str) -> Result<Output> {
        let mut child = Command::new("ssh")
            .arg("-i")
            .arg(&self.key)
            .args(["-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes"])
            .args([
                "-o",
                "StrictHostKeyChecking=no",
                "-o",
                "UserKnownHostsFile=/dev/null",
            ])
            .args(["-o", "LogLevel=ERROR", "-o", "ConnectTimeout=5"])
            // A command that hangs ends with the connection.
            .args([
                "-o",
                "ServerAliveInterval=15",
                "-o",
                "ServerAliveCountMax=20",
            ])
            .arg("-p")
            .arg(self.port.to_string())
            .arg(format!("{}@127.0.0.1", self.user))
            .args(["bash", "-ls"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("starting ssh")?;
        if let Some(mut stdin) = child.stdin.take() {
            // A connection that fails breaks the pipe; the status tells.
            let _ = writeln!(stdin, "{{\n{script}\n}} </dev/null");
        }
        let output = child.wait_with_output()?;
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        Ok(Output {
            status: output.status.code().unwrap_or(-1),
            text: text.trim().to_string(),
        })
    }

    /// [`run`](Self::run) as root.
    pub fn sudo(&self, script: &str) -> Result<Output> {
        // `-k` forgets an earlier permission, so the password is always read and never reaches the
        // script's input.
        self.run(&format!(
            "printf '%s\\n' {} | sudo -k -S -p '' bash -c {}",
            quote(&self.password),
            quote(script)
        ))
    }

    /// Waits until the system lets us in.
    pub fn wait(&self, timeout: Duration) -> Result<()> {
        let started = Instant::now();
        loop {
            let output = self.run("true")?;
            if output.status == 0 {
                return Ok(());
            }
            if started.elapsed() > timeout {
                bail!("SSH did not answer: {}", output.text);
            }
            thread::sleep(Duration::from_secs(2));
        }
    }
}
