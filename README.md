# Crucible

An opinionated Arch Linux installer written in Rust, with the scripts that put it on a bootable USB stick. It does the job of `archinstall` for one well-tested system layout: you set a few things on one screen, or hand it a file, and get an Arch system with Rust ready to use.

**Documentation: [docs/](./docs/index.md)** (installing, configuration, design, testing)

> **Status: 0.1.0.** Tested end to end in virtual machines, not yet on real hardware. It erases the disk you choose.

## Purpose

* **One layout, tested whole.** UEFI, btrfs subvolumes, unified kernel images and systemd-boot, instead of every combination of filesystem and boot loader.
* **Rust from the first boot.** The stable toolchain is on the stick and in every installed system.
* **No network needed.** The stick carries its own package repository; the newest packages from the mirrors are a setting away.
* **Careful with disks.** Disks in use are refused, every package is resolved before anything is erased, and the disk's name is typed to confirm.
* **Repeatable.** One TOML file describes the system, and can travel on the stick.

## What you get

| Area | Installed system |
| --- | --- |
| Disk | GPT, 1 GiB EFI partition, btrfs with `@`, `@home`, `@log`, `@pkg`, `@.snapshots` (zstd), zram swap |
| Boot | unified kernel images (default and fallback) started by systemd-boot |
| Rust | `rustup` with stable, clippy, rustfmt, rust-analyzer and sources; `gcc` to link |
| Network | NetworkManager with iwd; known Wi-Fi networks are carried over |
| Encryption (optional) | LUKS2 on the root partition, TPM2 unlocking |
| Secure Boot (optional) | your own keys with `sbctl`, next to Microsoft's |
| Desktop (optional) | Hyprland, greetd, PipeWire, graphics drivers for the cards found |
| Development (optional) | git, fish, paru, sccache, cargo-nextest, cargo-llvm-cov, cargo-deny, cargo-audit |

## Quick start

On an Arch system:

```sh
foreman run setup                        # archiso, QEMU and friends (sudo pacman)
rustup default stable

foreman run usb-list                     # find the stick
DEVICE=/dev/sdX foreman run usb          # build the ISO and write it
```

Without [foreman](https://github.com/lorehaven/forge) the same is `./scripts/make-usb.sh /dev/sdX`.

Boot the stick in UEFI mode **with Secure Boot disabled** (the stick is not signed). The installer opens on the first console. The [installing guide](./docs/installing.md) covers the screens, unattended installs and what to do afterwards.

To look around without a stick, on any Linux machine and without root:

```sh
cargo run -- --dry-run                   # the screens; nothing is written
```

## Command line

```text
crucible                           the installer screens
crucible --dry-run                 the screens, writing nothing
crucible plan -c FILE              every command and file of an installation
crucible install -c FILE [--yes]   install without the screens
crucible packages [--all]          the packages
crucible probe                     what was found on this machine
crucible config [-c FILE]          the configuration with every setting
```

## Configuration

```toml
[disk]
device = "/dev/nvme0n1"     # erased
encrypt = true

[user]
name = "ada"
shell = "fish"

[packages]
profile = "desktop"
```

Every key is described in the [configuration reference](./docs/configuration.md); [`examples/`](./examples/) has a desktop and a server.

## Development

| Command | Does |
| --- | --- |
| `foreman test` | unit tests |
| `foreman run check` | formatting, lints, unit tests, script syntax |
| `foreman run docs` | checks the documentation book (needs `anvil`) |
| `foreman run e2e` | builds a stick and installs from it in virtual machines; KVM, no root |
| `foreman run dry-run` | the installer screens, writing nothing |
| `foreman run qemu` | boots the ISO of `./out` in a window |
| `foreman run qemu-disk` | boots the disk installed there |

`foreman list` shows every flow; the head of [`foreman.toml`](./foreman.toml) shows how to call them. Dependencies come from the `ennor` registry set in [`.cargo/config.toml`](./.cargo/config.toml).

## Layout

| Path | Content |
| --- | --- |
| [`src/`](./src/) | the installer: configuration, hardware facts, planning, execution, screens |
| [`tests/`](./tests/) | its unit tests |
| [`e2e/`](./e2e/) | the virtual machine tests |
| [`scripts/`](./scripts/) | building the ISO, writing the stick, trying it in QEMU |
| [`examples/`](./examples/) | configurations |
| [`docs/`](./docs/) | documentation |

Built on [Quench](https://github.com/lorehaven/quench) (`quench-args`, `quench-cli`, `quench-core`, `quench-serde`, `quench-test`), with no other direct dependencies and no `unsafe`.

## Not supported

BIOS boot, dual boot or keeping partitions, manual partitioning, other filesystems and boot loaders, a Wi-Fi screen (use `iwctl`), and machines other than x86-64.

## License

MIT, see [LICENSE](./LICENSE).

An ISO built with these scripts is a separate matter: it contains Arch Linux packages under their own licenses, and a live system made from archiso's `releng` profile (GPL-3.0-or-later), which `build-iso.sh` copies from your machine and changes at build time. Neither is part of this repository.
