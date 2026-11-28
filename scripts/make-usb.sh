#!/usr/bin/env bash
# Builds the installer ISO and writes it to a USB stick.
#
#   make-usb.sh /dev/sdX [options of build-iso.sh]
set -euo pipefail

here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)

if (($# == 0)) || [[ $1 == -* ]]; then
    echo "Usage: make-usb.sh DEVICE [options of build-iso.sh]" >&2
    "$here/write-usb.sh" --list >&2
    exit 2
fi
device=$1
shift
# Before the long build, not after it.
"$here/write-usb.sh" --check "$device"

out=$(mktemp -d "${TMPDIR:-/var/tmp}/crucible-out.XXXXXX")
trap 'rm -rf -- "$out"' EXIT
# Nothing in the build reads the input, which is left for the confirmation of write-usb.sh.
"$here/build-iso.sh" "$@" --out "$out" </dev/null
"$here/write-usb.sh" "$out"/crucible-*.iso "$device"
