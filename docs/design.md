---
title: Design
nav_order: 4
---

## Stages

```text
facts  (what the machine is) ─┐
                              ├─> plan (steps, pure) ─> exec (runs them)
config (what is wanted)    ───┘                          ▲
         ▲                                               │ events
         └────────────── tui (edits, watches) ───────────┘
```

* `facts` reads files under a root directory and `lsblk`. Tests build a machine in a temporary
  directory.
* `plan` is a pure function of configuration, facts, passwords and identifiers. Nothing is looked
  up while installing: filesystem UUIDs are chosen beforehand and passed to `mkfs` and
  `cryptsetup`, so `fstab` and the kernel command line are known in advance and `crucible plan` is
  exact.
* `exec` runs programs without a shell, merges their output, and always runs the teardown.
* `tui` is a state machine (`app`) and a renderer to lines (`view`), both tested without a
  terminal.

## Where speed comes from

* The packages are read straight from the stick (`CacheDir` points at its repository), without a
  copy first.
* The initramfs configuration, mkinitcpio preset, kernel command line and console keymap are
  written before `pacstrap`, so the images are built once instead of built and then rebuilt.
* The live system and its initramfs are compressed with zstd instead of xz.
* The Rust toolchain is copied from the stick instead of downloaded.

## Safety rules

1. A disk with anything mounted or used as swap is refused, as are the installation medium and
   read-only disks. Only mounts under the installer's own target (`/run/crucible/target`) count as
   leftovers of an earlier attempt.
2. The package set is resolved (`pacman -Sp`) before the first write to the disk.
3. The disk's name is typed to confirm (`--yes` skips this for unattended use).
4. Passwords go to programs on standard input only. They are not in arguments, the plan or the log.
5. Configuration values that end up in files or commands are checked against a strict form.
6. `write-usb.sh` writes only whole USB or removable disks that the system does not use, and
   reads the result back.

## Choices

| Choice | Reason |
| --- | --- |
| Unified kernel images + systemd-boot | one signed file per kernel for Secure Boot |
| `sbctl` keys plus Microsoft's | many graphics cards need Microsoft's keys for their firmware |
| TPM enrolled after the first boot | PCR 7 differs between the stick's boot and the installed system's |
| `copytoram=n` | the package repository stays readable on the stick |
| Root account locked | administration through `sudo` |

## The stick

`build-iso.sh` copies archiso's `releng` profile at build time and patches the copy, so it follows
upstream. The package repository is placed in mkarchiso's `iso/` work directory, outside the
compressed system image:

```text
/crucible/repo/        official packages and crucible.db
/crucible/aur/         paru and crucible-aur.db
/crucible/config.toml  optional starting configuration
/arch/...              the live system, with /opt/crucible/rustup and /usr/local/bin/crucible
```
