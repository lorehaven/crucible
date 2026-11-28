---
title: Configuration
nav_order: 3
---

A TOML file describes the whole system. Give it to the installer with `--config`, or to `build-iso.sh --config` to put it on the stick, where it becomes the starting point of the screens.

Every key is optional in the file and unknown keys are errors. `disk.device`, `user.name` and a password must be known before an installation can start. `crucible config -c FILE` prints a file with every setting filled in.

## [system]

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `hostname` | string | `"arch"` | letters, digits and inner hyphens, at most 63 |
| `timezone` | string | `"UTC"` | such as `"Europe/Warsaw"` |
| `locale` | string | `"en_US.UTF-8"` | a UTF-8 locale; `en_US.UTF-8` is generated too |
| `keymap` | string | `"us"` | console keymap, as `loadkeys` takes it |
| `ssh` | bool | `false` | install and enable the OpenSSH server |

## [disk]

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `device` | string | unset | the whole disk, such as `"/dev/nvme0n1"`; **it is erased** |
| `encrypt` | bool | `false` | LUKS2 on the root partition |
| `passphrase_file` | string | unset | `crucible install` reads the passphrase from the first line of this file; the screens always ask |
| `tpm2` | bool | `false` | prepare TPM2 unlocking (needs `encrypt` and a TPM2); enrolled after the first boot |
| `zram` | bool | `true` | compressed swap in memory |

## [boot]

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `secure_boot` | bool | `false` | create keys, sign the boot loader and kernel images, enrol in Setup Mode |
| `kernel_params` | array of string | `[]` | added to the kernel command line, one parameter per entry |

## [user]

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `name` | string | `""` | `a-z`, digits, `_`, `-`, starting with a letter or `_`; not `root` |
| `password_hash` | string | unset | from `openssl passwd -6`; without it the password is asked for |
| `shell` | `"bash"`, `"zsh"`, `"fish"` | `"bash"` | login shell |
| `authorized_keys` | array of string | `[]` | public keys allowed to log in over SSH |

## [packages]

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `source` | `"auto"`, `"offline"`, `"online"` | `"auto"` | the stick's packages when it carries them, only those, or the mirrors |
| `profile` | `"minimal"`, `"desktop"` | `"minimal"` | console only, or Hyprland |
| `gpu` | `"auto"`, `"amd"`, `"intel"`, `"nvidia"`, `"none"` | `"auto"` | graphics drivers, for the desktop |
| `dev_tools` | bool | `true` | the development toolset |
| `extra` | array of string | `[]` | more packages from the official repositories |

## Secrets

A file with a `password_hash` is a secret, and so is a stick built with it. The passphrase is never part of the configuration. Passwords are handed to programs on their standard input and are not written to the log.

## Example

An encrypted desktop with Secure Boot:

```toml
[system]
hostname = "lorien"
timezone = "Europe/Warsaw"
keymap = "pl"

[disk]
device = "/dev/nvme0n1"
encrypt = true

[boot]
secure_boot = true

[user]
name = "ada"
shell = "fish"

[packages]
profile = "desktop"
extra = ["firefox"]
```
