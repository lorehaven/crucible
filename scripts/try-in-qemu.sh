#!/usr/bin/env bash
# Boots the installer ISO in a virtual machine, as a USB stick, with an empty disk to install on.
#
#   try-in-qemu.sh [--secure-boot] [--offline] [ISO]
#
# Without an ISO it boots the installed disk. The disk and the firmware settings stay in
# ./out/vm between runs; delete that directory to start afresh.
set -euo pipefail

here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
ovmf=/usr/share/edk2/x64
code=OVMF_CODE.4m.fd
network=(-nic user,model=virtio-net-pci)
iso=

die() { printf 'try-in-qemu: %s\n' "$*" >&2; exit 1; }

while (($#)); do
    case $1 in
        --secure-boot) code=OVMF_CODE.secboot.4m.fd; shift ;;
        --offline) network=(-nic none); shift ;;
        -h | --help) sed -n '2,9s/^# \{0,1\}//p' "$0"; exit ;;
        -*) die "unknown option: $1" ;;
        *) iso=$(realpath -e -- "$1"); shift ;;
    esac
done

command -v qemu-system-x86_64 >/dev/null || die "qemu is missing (pacman -S qemu-desktop)"
[[ -f $ovmf/$code ]] || die "the UEFI firmware is missing (pacman -S edk2-ovmf)"

vm=$here/out/vm
mkdir -p "$vm"
[[ -f $vm/disk.qcow2 ]] || qemu-img create -q -f qcow2 "$vm/disk.qcow2" 40G
# A fresh set of variables has no keys: the firmware is in Setup Mode.
[[ -f $vm/vars.fd ]] || cp "$ovmf/OVMF_VARS.4m.fd" "$vm/vars.fd"

args=(
    -machine q35,accel=kvm,smm=on -cpu host -smp 4 -m 6G
    -global driver=cfi.pflash01,property=secure,value=on
    -drive "if=pflash,format=raw,readonly=on,file=$ovmf/$code"
    -drive "if=pflash,format=raw,file=$vm/vars.fd"
    -drive "if=none,id=disk,format=qcow2,file=$vm/disk.qcow2"
    -device virtio-blk-pci,drive=disk,bootindex=2
    -device virtio-vga
    "${network[@]}"
)
if [[ -n $iso ]]; then
    args+=(
        -device qemu-xhci
        -drive "if=none,id=stick,format=raw,readonly=on,file=$iso"
        -device usb-storage,drive=stick,removable=on,bootindex=1
    )
fi
exec qemu-system-x86_64 "${args[@]}"
