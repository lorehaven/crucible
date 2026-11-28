---
title: Installing
nav_order: 2
---

## What you need

| | |
| --- | --- |
| Target machine | x86-64, booted in UEFI mode, a disk of at least 16 GiB that may be erased |
| Stick | the ISO is a little over 3 GB with the package bundle; use a stick of 8 GB or more |
| Building the stick | an Arch system with `archiso`, `base-devel`, `git`, `rustup` and a network |

## Make the stick

```sh
foreman run setup                        # the tools (sudo pacman)
rustup default stable
foreman run usb-list                     # find the stick
DEVICE=/dev/sdX foreman run usb          # build the ISO and write it
```

`write-usb.sh` writes only a whole USB or removable disk that the running system does not use, asks you to type its path, and reads the stick back afterwards.

To build once and write several times, or to give the stick a configuration to start from:

```sh
./scripts/build-iso.sh --config my.toml
./scripts/write-usb.sh out/crucible-*.iso /dev/sdX
```

| `build-iso.sh` option | Effect |
| --- | --- |
| `-c`, `--config FILE` | starting configuration on the stick; its `extra` packages join the bundle |
| `-o`, `--out DIR` | where the ISO goes (default `./out`) |
| `--cache DIR` | downloads and work files (default `~/.cache/crucible`) |
| `--binary FILE` | use this static `crucible` instead of building one |
| `--online-only` | no package bundle: a much smaller ISO that installs from the mirrors |
| `--no-aur` | do not build `paru` |
| `--no-rust` | no toolchain on the stick; installations download it |

Building `paru` runs its AUR `PKGBUILD` on your machine, as your user. The build also stops if your machine is too far behind the packages it is bundling, because `paru` is compiled against your libraries: run `sudo pacman -Syu`, or use `--no-aur`.

The packages on a stick age. Build it again when you want newer ones, or install with `online`.

## Boot it

Disable **Secure Boot** in the firmware (the stick is not signed), and boot the stick in UEFI mode.

If you want your own Secure Boot keys enrolled during the installation, also put the firmware in **Setup Mode**. The installer shows whether it is.

For an online installation over Wi-Fi: quit the installer with `q`, connect with `iwctl`, and run `crucible`. A cable needs nothing.

## The screens

One menu holds every setting. **Keyboard** comes first so that passwords are typed with the layout the new system will have.

| Key | Does |
| --- | --- |
| Up, Down (or `k`, `j`) | move |
| Enter or Space | change the setting |
| `s` | save the settings as a configuration file |
| `q` or Ctrl-C | quit to the shell |

In a list, type to narrow it down. In a field, Ctrl-U clears and Esc goes back.

| Setting | Notes |
| --- | --- |
| Disk | disks that cannot be used say why |
| Encryption, Passphrase | the passphrase is asked for as soon as encryption is switched on |
| TPM2 unlock | shown when encryption is on and a TPM2 is present |
| Secure Boot | creates keys and signs; enrols them if the firmware is in Setup Mode |
| Profile, GPU driver | `minimal` (console) or `desktop`; `auto` installs drivers for every card found |
| Dev toolset | git, fish, paru, sccache and the cargo tools |
| Packages | `auto` uses the stick's when it has them; `offline`; `online` |
| Extra packages | names separated by spaces; offline they must be on the stick |
| User, Password, Shell | the user may use `sudo`; the root account is locked |
| Hostname, Time zone, Locale, SSH server | |

**Install** opens a review. Type the name of the disk (for example `nvme0n1`) to start. Nothing is written before that, and the disk is not touched until every package has been resolved.

If a step fails, the screen says which and why. Esc returns to the settings, and the next attempt first cleans up what the failed one left mounted.

## Without the screens

```sh
crucible plan -c my.toml                 # read what would happen
crucible install -c my.toml              # asks for passwords and the disk's name
crucible install -c my.toml --yes        # erases without asking
```

Passwords come from `user.password_hash` and `disk.passphrase_file` when set, and are asked for otherwise. See the [configuration reference](configuration.md).

## Afterwards

Remove the stick and reboot.

| If | Then |
| --- | --- |
| you installed offline | run `sudo pacman -Syu` once there is a network; there are no package databases yet |
| Secure Boot keys were enrolled | enable Secure Boot in the firmware, if it is not enabled by itself |
| keys were created but not enrolled | put the firmware in Setup Mode, run `sudo sbctl enroll-keys --microsoft`, enable Secure Boot |
| you chose TPM2 unlocking | with Secure Boot in its final state, run `sudo crucible-tpm-enroll` |
| you chose the desktop | log in on the greeter; Hyprland starts with its generated configuration (Super+Q opens a terminal) |

The log of the installation is kept in `/var/log/crucible.log`. It holds no passwords.
