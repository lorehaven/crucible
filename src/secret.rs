//! Passwords: values that never show up in debug output, and the crypt hash `chpasswd` takes.

use std::fmt;
use std::io::{self, Write};
use std::process::{Command, Stdio};

/// A password or passphrase. `Debug` prints a placeholder.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The value itself, for handing to a program on its standard input.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// The SHA-512 crypt hash of `password`, made by `openssl passwd`. The password goes in on standard
/// input, so it never appears in a process list.
pub fn hash_password(password: &Secret) -> io::Result<String> {
    let mut child = Command::new("openssl")
        .args(["passwd", "-6", "-stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        writeln!(stdin, "{}", password.expose())?;
    }
    let output = child.wait_with_output()?;
    let hash = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !output.status.success() || !hash.starts_with("$6$") {
        return Err(io::Error::other("openssl could not hash the password"));
    }
    Ok(hash)
}
