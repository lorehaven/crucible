#!/usr/bin/env bash
# Writes an ISO to a USB stick and reads it back. Everything on the stick is erased.
set -euo pipefail

usage() {
    cat <<USAGE
Usage: write-usb.sh ISO DEVICE     write ISO to DEVICE, such as /dev/sdd
       write-usb.sh --check DEVICE only say whether DEVICE may be written
       write-usb.sh --list         show the USB and removable disks
USAGE
}

die() { printf 'write-usb: %s\n' "$*" >&2; exit 1; }

list() {
    lsblk --nodeps --paths --output NAME,SIZE,TRAN,RM,MODEL |
        awk 'NR == 1 || $3 == "usb" || $4 == 1'
}

# Refuses everything but a whole USB or removable disk that the running system does not use.
check() {
    local device=$1 type transport removable mount
    [[ -b $device ]] || die "$device is not a block device"
    type=$(lsblk --nodeps --noheadings --output TYPE -- "$device" | tr -d ' ')
    [[ $type == disk ]] || die "$device is a $type, not a whole disk"
    transport=$(lsblk --nodeps --noheadings --output TRAN -- "$device" | tr -d ' ')
    removable=$(lsblk --nodeps --noheadings --output RM -- "$device" | tr -d ' ')
    [[ $transport == usb || $removable == 1 ]] ||
        die "$device is neither a USB nor a removable disk (see --list)"
    # Raw output writes a space in a path as \x20, which stays one line each.
    while read -r mount; do
        case $mount in
            '' | /run/media/* | /media/* | /mnt/*) ;;
            *) die "$device is in use by this system ($mount)" ;;
        esac
    done < <(lsblk --noheadings --raw --output MOUNTPOINTS -- "$device")
}

case ${1:-} in
    -h | --help) usage; exit ;;
    --list) list; exit ;;
    --check)
        check "$(realpath -e -- "${2:?}")"
        exit
        ;;
esac
(($# == 2)) || { usage >&2; exit 2; }

iso=$(realpath -e -- "$1")
device=$(realpath -e -- "$2")
[[ -f $iso ]] || die "$iso is not a file"
check "$device"

size=$(stat --format=%s -- "$iso")
capacity=$(lsblk --nodeps --noheadings --bytes --output SIZE -- "$device" | tr -d ' ')
((capacity >= size)) || die "the stick is too small: $capacity bytes for an ISO of $size"

echo "Writing $iso ($(numfmt --to=iec "$size")) to:"
lsblk --paths --output NAME,SIZE,TRAN,MODEL,FSTYPE,LABEL,MOUNTPOINTS -- "$device"
echo
read -r -p "EVERYTHING on $device will be erased. Type $device to go on: " answer
[[ $answer == "$device" ]] || die "not confirmed, nothing was written"
# The disks may have changed while the question waited.
check "$device"

while read -r partition mount; do
    [[ -z $mount ]] || sudo umount -- "$partition"
done < <(lsblk --noheadings --raw --paths --output NAME,MOUNTPOINT -- "$device")

sudo dd if="$iso" of="$device" bs=4M oflag=direct conv=fsync status=progress
sudo blockdev --flushbufs "$device"

echo "Reading it back"
sudo dd if="$device" bs=4M iflag=direct,count_bytes count="$size" status=progress |
    cmp - "$iso" || die "the stick does not hold what was written; try another one"
echo "Done. $device boots in UEFI mode, with Secure Boot disabled."
