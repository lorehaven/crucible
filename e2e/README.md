# crucible-e2e
End-to-end tests of Crucible in virtual machines: build the stick, install, boot, check.

## What it is
`crucible-e2e` makes a USB stick the way a user does (`make-usb.sh`, onto a virtual stick, inside a virtual Arch system), boots it on empty virtual machines, installs through the screens and from the command line, boots what was installed and checks it. It needs KVM and a network, and no root. Nothing but virtual disks is written.

## Use cases
- Prove that a change to the installer or the scripts still produces a system that boots.
- Reproduce a failed installation, with the serial logs, screenshots and disk kept.
- Check a newer archiso profile or newer packages before writing a real stick.

## Example
```sh
foreman run e2e                              # everything
SCENARIO=unattended foreman run e2e          # one scenario
cargo run -p crucible-e2e -- list            # what there is
cargo run -p crucible-e2e -- --help
```

## Documentation
Full documentation: [testing](../docs/testing.md)
