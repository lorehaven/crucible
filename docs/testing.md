---
title: Testing
nav_order: 5
---

| Level | Command | Needs | Covers |
| --- | --- | --- | --- |
| unit | `foreman test` | cargo | configuration, planning, execution, screens, the test harness |
| checks | `foreman run check` | cargo | the above plus formatting, lints and script syntax |
| end to end | `foreman run e2e` | KVM, QEMU, a network | the stick and real installations, in virtual machines |

## End to end

```sh
foreman run e2e                              # everything
SCENARIO=unattended foreman run e2e          # some scenarios
foreman run e2e-stick                        # make the test stick again
foreman run e2e-list
foreman run e2e-clean                        # logs and disks; e2e-clean-all also downloads
```

The same without foreman: `cargo run -p crucible-e2e -- run [SCENARIO...]`.

No root is needed on the host, and nothing but virtual disks is written.

### The stick

1. The official Arch ISO is downloaded and checked (checksum, and its signature where the host
   has a pacman keyring), then booted with QEMU as the **builder**.
2. In the builder, `write-usb.sh` must refuse a disk that is not a USB stick, and must write
   nothing without confirmation.
3. `make-usb.sh` builds the ISO and writes it to a **virtual USB stick**, with a configuration made
   for the tests: SSH with a key of their own, the serial console, a desktop and one extra package.

The stick is kept and only made again when the installer, a script or that configuration changed,
or with `--rebuild`. Its packages age meanwhile, so rebuild after a long break. The builder's disk
keeps the downloads, and an Arch host lends it its package cache.
A builder that was not shut down cleanly, after Ctrl-C for instance, gets a new disk.

### Scenarios

Each starts with an empty disk, boots the stick, installs, boots the installed disk and checks it.

| Scenario | How | What is special |
| --- | --- | --- |
| `desktop` | offline, keys typed into the screens | LUKS2, Secure Boot enrolment, the confirmation, `r` to reboot, login to Hyprland |
| `unattended` | offline, `crucible install` | the stick as target, a missing confirmation and a missing package leave the disk untouched; Polish locale; the passphrase typed after 110 s |
| `online` | from the mirrors | package databases, development tools, zsh |

Of every installed system it checks: no failed units, the btrfs subvolumes, zram, the kernel
command line, hostname, time zone, locale, keymap, shell, locked root, Secure Boot state and
signatures, that `cargo` builds and runs a program with the user's own stable toolchain, which
packages are there, and that the installation log holds no password.

### When something fails

Everything is under `~/.cache/crucible-e2e/runs/<scenario>/` (change it with `--work` or
`CRUCIBLE_E2E_DIR`):

* `*-serial.log`, `*-console.log`, `*-qemu.log`: what each machine said
* `*.png`: screenshots, `failure.png` and `failure-screen.txt` at the point of failure
* `build.log` (in `stick/`): the output of `make-usb.sh`
* `disk.qcow2`: kept for scenarios that failed

`runs/summary.txt` has the table of the last run.

### How the harness drives a machine

| Need | Means |
| --- | --- |
| a shell on the live system | a virtio console (`hvc0`), which systemd gives a login prompt unasked |
| reading the installer's screen | `/dev/vcs1`, the text of the first console |
| typing | QEMU's `send-key`, the same path as a real keyboard |
| the passphrase prompt | the serial line, through a kernel parameter in the test configuration |
| checking the installed system | SSH with the tests' key |

### Not covered

Real hardware and its graphics drivers, Wi-Fi, TPM2 unlocking (no virtual TPM is set up),
firmware that already has Secure Boot keys, and BIOS machines.
