//! The machine the tests run on: its tools, the work directory and the downloads.

use quench_core::{Context, Result, bail, err};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const OVMF: &str = "/usr/share/edk2/x64";
const FALLBACK_MIRROR: &str = "https://geo.mirror.pkgbuild.com";
const KEYRING: &str = "/etc/pacman.d/gnupg/pubring.gpg";

/// The directories of a test installation. Everything large lives under `work`.
#[derive(Debug, Clone)]
pub struct Paths {
    /// The repository.
    pub project: PathBuf,
    pub work: PathBuf,
}

impl Paths {
    #[must_use]
    pub fn downloads(&self) -> PathBuf {
        self.work.join("downloads")
    }

    /// What the stick is made from and with; kept between runs.
    #[must_use]
    pub fn builder(&self) -> PathBuf {
        self.work.join("builder")
    }

    #[must_use]
    pub fn runs(&self) -> PathBuf {
        self.work.join("runs")
    }

    #[must_use]
    pub fn stick(&self) -> PathBuf {
        self.builder().join("stick.img")
    }

    #[must_use]
    pub fn ssh_key(&self) -> PathBuf {
        self.builder().join("ssh_key")
    }

    /// A fresh directory for the logs, screenshots and disks of one scenario.
    pub fn fresh_run(&self, name: &str) -> Result<PathBuf> {
        let dir = self.runs().join(name);
        if dir.exists() {
            fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()))?;
        }
        fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        Ok(dir)
    }
}

/// UEFI firmware, with or without Secure Boot support.
#[must_use]
pub fn firmware_code(secure: bool) -> PathBuf {
    let name = if secure {
        "OVMF_CODE.secboot.4m.fd"
    } else {
        "OVMF_CODE.4m.fd"
    };
    Path::new(OVMF).join(name)
}

/// A fresh set of firmware variables: no keys, so Secure Boot is in Setup Mode.
pub fn fresh_variables(to: &Path) -> Result<()> {
    let from = Path::new(OVMF).join("OVMF_VARS.4m.fd");
    fs::copy(&from, to).with_context(|| format!("copying {}", from.display()))?;
    Ok(())
}

/// Fails with everything that is missing, before any long work starts.
pub fn require() -> Result<()> {
    let mut missing = Vec::new();
    for (program, package) in [
        ("qemu-system-x86_64", "qemu-desktop"),
        ("qemu-img", "qemu-img"),
        ("bsdtar", "libarchive"),
        ("curl", "curl"),
        ("sha256sum", "coreutils"),
        ("ssh", "openssh"),
        ("ssh-keygen", "openssh"),
        ("openssl", "openssl"),
        ("cargo", "rustup"),
    ] {
        let found = std::env::var_os("PATH")
            .is_some_and(|path| std::env::split_paths(&path).any(|d| d.join(program).is_file()));
        if !found {
            missing.push(format!("{program} (pacman -S {package})"));
        }
    }
    if !firmware_code(true).is_file() {
        missing.push("UEFI firmware (pacman -S edk2-ovmf)".into());
    }
    if fs::File::options()
        .read(true)
        .write(true)
        .open("/dev/kvm")
        .is_err()
    {
        missing.push("access to /dev/kvm".into());
    }
    if missing.is_empty() {
        Ok(())
    } else {
        bail!("missing: {}", missing.join(", "))
    }
}

/// Runs a program to its end; its error output is part of a failure.
pub fn run(command: &mut Command) -> Result<String> {
    let shown = format!("{command:?}");
    let output = command
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {shown}"))?;
    if !output.status.success() {
        bail!(
            "{shown} failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The first mirror of this machine, if it is an Arch system.
#[must_use]
pub fn mirror(mirrorlist: &str) -> String {
    mirrorlist
        .lines()
        .filter_map(|line| line.trim().strip_prefix("Server"))
        .filter_map(|rest| rest.trim_start().strip_prefix('='))
        .find_map(|url| url.trim().split_once("/$repo").map(|(base, _)| base.into()))
        .unwrap_or_else(|| FALLBACK_MIRROR.into())
}

/// The name and checksum of the dated ISO in a `sha256sums.txt`.
#[must_use]
pub fn latest_iso(sums: &str) -> Option<(String, String)> {
    sums.lines()
        .filter_map(|line| line.split_once("  "))
        .find(|(_, name)| {
            name.strip_prefix("archlinux-")
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
                && name.ends_with("-x86_64.iso")
        })
        .map(|(sum, name)| (name.to_string(), sum.to_string()))
}

fn fetch(url: &str, to: &Path) -> Result<()> {
    let partial = to.with_extension("part");
    run(Command::new("curl")
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--retry",
            "3",
        ])
        .arg("--output")
        .arg(&partial)
        .arg(url))?;
    fs::rename(&partial, to).with_context(|| format!("renaming to {}", to.display()))
}

fn checksum_matches(file: &Path, sum: &str) -> Result<bool> {
    let output = run(Command::new("sha256sum").arg(file))?;
    Ok(output.split_whitespace().next() == Some(sum))
}

/// The official Arch ISO the builder boots, downloaded and verified. Without a network the newest
/// one downloaded before is used.
pub fn base_iso(paths: &Paths) -> Result<PathBuf> {
    let downloads = paths.downloads();
    fs::create_dir_all(&downloads).context("creating the download directory")?;
    let mirror = mirror(&fs::read_to_string("/etc/pacman.d/mirrorlist").unwrap_or_default());
    let sums = downloads.join("sha256sums.txt");
    if let Err(error) = fetch(&format!("{mirror}/iso/latest/sha256sums.txt"), &sums) {
        let mut old: Vec<PathBuf> = fs::read_dir(&downloads)?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|e| e == "iso"))
            .collect();
        old.sort();
        return old
            .pop()
            .ok_or_else(|| err!("no Arch ISO, and none can be downloaded: {error}"));
    }
    let text = fs::read_to_string(&sums)?;
    let (name, sum) =
        latest_iso(&text).ok_or_else(|| err!("no ISO is listed at {mirror}/iso/latest"))?;
    let iso = downloads.join(&name);
    if iso.is_file() && checksum_matches(&iso, &sum)? {
        return Ok(iso);
    }
    println!("downloading {name} from {mirror}");
    fetch(&format!("{mirror}/iso/latest/{name}"), &iso)?;
    if !checksum_matches(&iso, &sum)? {
        fs::remove_file(&iso)?;
        bail!("{name} does not match its checksum");
    }
    // The checksum comes from the same mirror; the signature does not depend on it.
    if Path::new(KEYRING).is_file() {
        let signature = downloads.join(format!("{name}.sig"));
        fetch(&format!("{mirror}/iso/latest/{name}.sig"), &signature)?;
        if let Err(error) = run(Command::new("gpgv")
            .args(["--keyring", KEYRING])
            .arg(&signature)
            .arg(&iso))
        {
            fs::remove_file(&iso)?;
            bail!("the signature of {name} does not verify: {error}");
        }
    } else {
        println!("warning: no pacman keyring here, the ISO's signature is not checked");
    }
    Ok(iso)
}

/// The public half of the key the tests log in with, made on first use.
pub fn ssh_public_key(paths: &Paths) -> Result<String> {
    let key = paths.ssh_key();
    if !key.is_file() {
        fs::create_dir_all(paths.builder())?;
        run(Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "crucible-e2e", "-f"])
            .arg(&key))?;
    }
    let public = fs::read_to_string(key.with_extension("pub")).context("reading the public key")?;
    Ok(public.trim().to_string())
}
