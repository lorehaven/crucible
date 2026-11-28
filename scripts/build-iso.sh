#!/usr/bin/env bash
# Builds the installer ISO: the Arch "releng" rescue system, with crucible starting on the first
# console, a Rust toolchain, and the packages for offline installation next to it.
#
# Run as your own user. sudo is used for the steps that need root (pacman downloads, mkarchiso).
set -euo pipefail

here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
releng=/usr/share/archiso/configs/releng
target=x86_64-unknown-linux-gnu

config=
binary=
out=$here/out
cache=${CRUCIBLE_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/crucible}
with_bundle=1
with_aur=1
with_rust=1

usage() {
    cat <<USAGE
Usage: build-iso.sh [options]

  -c, --config FILE   put FILE on the stick as the installer's starting configuration;
                      its extra packages are added to the offline bundle
  -o, --out DIR       where the ISO goes (default: ./out)
      --cache DIR     downloads and work files (default: ~/.cache/crucible)
      --binary FILE   use this static crucible binary instead of building one
      --online-only   no package bundle: a small ISO that installs from the mirrors
      --no-aur        do not build paru from the AUR
      --no-rust       no Rust toolchain on the stick (installs then download it)
  -h, --help
USAGE
}

say() { printf '\n\033[1;36m==> %s\033[0m\n' "$*"; }
die() { printf 'build-iso: %s\n' "$*" >&2; exit 1; }

while (($#)); do
    case $1 in
        -c | --config) config=$(realpath -e -- "${2:?}"); shift 2 ;;
        -o | --out) out=$(realpath -m -- "${2:?}"); shift 2 ;;
        --cache) cache=$(realpath -m -- "${2:?}"); shift 2 ;;
        --binary) binary=$(realpath -e -- "${2:?}"); shift 2 ;;
        --online-only) with_bundle=0; with_aur=0; shift ;;
        --no-aur) with_aur=0; shift ;;
        --no-rust) with_rust=0; shift ;;
        -h | --help) usage; exit ;;
        *) usage >&2; die "unknown option: $1" ;;
    esac
done

((EUID != 0)) || die "run as your own user, not root"
need() { command -v "$1" >/dev/null || die "$1 is missing (pacman -S $2)"; }
need sudo sudo
need mkarchiso archiso
need repo-add pacman
need curl curl
[[ -d $releng ]] || die "$releng is missing (pacman -S archiso)"
[[ -n $binary ]] || need cargo rustup
((with_rust == 0)) || need rustup rustup
if ((with_aur)); then
    need git git
    need makepkg base-devel
fi
[[ $cache == /?*/?* ]] || die "the cache directory is too close to /: $cache"

profile=$cache/profile
medium=$cache/medium
work=$cache/work
mkdir -p "$cache" "$out"

if [[ -z $binary ]]; then
    say "Building crucible (static)"
    (cd "$here" && RUSTFLAGS='-C target-feature=+crt-static' \
        cargo build --release --target "$target" --target-dir "$here/target")
    binary=$here/target/$target/release/crucible
fi
config_args=()
if [[ -n $config ]]; then
    "$binary" config --config "$config" >/dev/null || die "cannot use $config"
    config_args=(--config "$config")
    if grep -Eq '^[[:space:]]*password_hash[[:space:]]*=' "$config"; then
        echo "warning: the stick will carry the password hash of $config" >&2
    fi
fi

say "Preparing the archiso profile"
rm -rf -- "$profile" "$medium"
cp -r -- "$releng" "$profile"
mkdir -p "$medium"
airootfs=$profile/airootfs

cat >>"$profile/profiledef.sh" <<PROFILE

# --- crucible ---
iso_name="crucible"
iso_label="CRUCIBLE_$(date +%Y%m)"
iso_publisher="Crucible"
iso_application="Crucible Arch Linux installer"
bootmodes=('uefi.systemd-boot')
# zstd unpacks several times faster than the xz of releng.
airootfs_image_tool_options=('-comp' 'zstd' '-Xcompression-level' '15' '-b' '1M')
file_permissions["/usr/local/bin/crucible"]="0:0:755"
PROFILE

sed -i '/^archinstall$/d' "$profile/packages.x86_64"
printf '%s\n' rustup gcc sbctl >>"$profile/packages.x86_64"

# The packages stay on the stick, so the system must not move into memory and unmount it.
entries=("$profile"/efiboot/loader/entries/*linux*.conf)
sed -i -e '/^options /s/$/ copytoram=n/' \
    -e 's/Arch Linux install medium/Crucible Arch installer/' "${entries[@]}"
grep -q 'copytoram=n' "${entries[0]}" || die "could not patch the boot entries of releng"
sed -i 's/^timeout .*/timeout 3/' "$profile/efiboot/loader/loader.conf"
sed -i -e 's/^COMPRESSION=.*/COMPRESSION="zstd"/' -e '/^COMPRESSION_OPTIONS=/d' \
    "$airootfs/etc/mkinitcpio.conf.d/archiso.conf"

# releng makes the pacman keyring once the clock is synchronised, and waits for that without end.
# Without a network it never happens and nothing could be installed: give up after a while and
# trust the hardware clock.
wait_sync=$airootfs/etc/systemd/system/systemd-time-wait-sync.service.d
install -d "$wait_sync"
printf '[Service]\nTimeoutStartSec=20\n' >"$wait_sync/offline.conf"

install -Dm755 -- "$binary" "$airootfs/usr/local/bin/crucible"
cat >>"$airootfs/root/.zlogin" <<'ZLOGIN'

if [[ $(tty) == "/dev/tty1" ]]; then
    crucible
    print "Run 'crucible' to open the installer again."
fi
ZLOGIN

if ((with_rust)); then
    say "Fetching the stable Rust toolchain"
    toolchain=$cache/rustup
    fetch_toolchain() (
        export RUSTUP_HOME=$toolchain
        unset RUSTUP_TOOLCHAIN
        rustup toolchain install stable --no-self-update --profile minimal \
            --component clippy,rustfmt,rust-analyzer,rust-src &&
            rustup default stable &&
            # An interrupted download can leave a toolchain that rustup takes for complete.
            echo 'fn main() {}' | rustup run stable rustc --crate-name check \
                --emit=metadata -o "$cache/rust-check.rmeta" - &&
            rustup run stable cargo --version &&
            rustup run stable cargo-clippy --version
    )
    if ! fetch_toolchain; then
        echo "the cached toolchain does not work, fetching it again" >&2
        rm -rf -- "$toolchain"
        fetch_toolchain || die "cannot get a working Rust toolchain"
    fi
    mkdir -p "$airootfs/opt/crucible/rustup" "$airootfs/etc/profile.d"
    cp -a -- "$toolchain/settings.toml" "$toolchain/toolchains" "$toolchain/update-hashes" \
        "$airootfs/opt/crucible/rustup/"
    echo 'export RUSTUP_HOME=/opt/crucible/rustup' >"$airootfs/etc/profile.d/crucible-rust.sh"
    # mkarchiso drops file modes: name every program of the toolchain.
    {
        echo 'file_permissions+=('
        (cd "$airootfs" && find opt/crucible/rustup -type f -perm -u+x \
            -printf '  ["/%p"]="0:0:755"\n')
        echo ')'
    } >>"$profile/profiledef.sh"
fi

if ((with_bundle)); then
    say "Downloading the packages for offline installation"
    repo=$medium/repo
    mkdir -p "$repo"
    conf=$cache/pacman-build.conf
    # Only the official repositories, whatever this machine has configured.
    cat >"$conf" <<CONF
[options]
Architecture = x86_64
SigLevel = Required DatabaseOptional
ParallelDownloads = 10

[core]
Include = /etc/pacman.d/mirrorlist

[extra]
Include = /etc/pacman.d/mirrorlist
CONF
    packages=$("$binary" packages --all "${config_args[@]}")
    mapfile -t packages <<<"$packages"
    # Only databases, quick to fetch; one left half written would stop every later build.
    sudo rm -rf -- "$cache/db"
    sudo mkdir -p "$cache/db" "$cache/pkg"
    pacman_build=(pacman --config "$conf" --dbpath "$cache/db"
        --cachedir "$cache/pkg" --cachedir /var/cache/pacman/pkg)
    sudo "${pacman_build[@]}" -Syw --noconfirm "${packages[@]}"
    resolved=$("${pacman_build[@]}" -Sp --noconfirm --print-format '%r %f' "${packages[@]}")

    signatures=$cache/signatures.curl
    : >"$signatures"
    count=0
    while read -r name file; do
        [[ -n $file ]] || continue
        source=$cache/pkg/$file
        [[ -f $source ]] || source=/var/cache/pacman/pkg/$file
        [[ -f $source ]] || die "$file was not downloaded"
        cp --reflink=auto -- "$source" "$repo/$file"
        if [[ -f $source.sig ]]; then
            cp -- "$source.sig" "$repo/$file.sig"
        else
            server=$(pacman-conf --config "$conf" --repo "$name" Server | head -n1)
            printf 'url = "%s/%s.sig"\noutput = "%s/%s.sig"\n' \
                "$server" "$file" "$repo" "$file" >>"$signatures"
        fi
        count=$((count + 1))
    done <<<"$resolved"
    if [[ -s $signatures ]]; then
        curl --fail --silent --show-error --location --retry 3 \
            --parallel --parallel-max 16 --config "$signatures"
    fi

    say "Indexing $count packages"
    (
        shopt -s nullglob
        files=()
        for file in "$repo"/*.pkg.tar.*; do
            [[ $file == *.sig ]] || files+=("$file")
        done
        repo-add --quiet --include-sigs "$repo/crucible.db.tar.gz" "${files[@]}"
    )
    rm -f -- "$repo"/crucible.files*
fi

if ((with_aur && with_bundle)); then
    # paru is compiled against this machine's libraries and installed next to the bundle's.
    for library in pacman openssl; do
        here_version=$(pacman -Q "$library" | cut -d' ' -f2)
        bundled=$(pacman --config "$conf" --dbpath "$cache/db" -Si "$library" |
            awk -F': ' '/^Version/ { print $2 }')
        [[ ${here_version%%.*} == "${bundled%%.*}" ]] ||
            die "$library is $here_version here but $bundled in the bundle: run 'sudo pacman -Syu' first, or use --no-aur"
    done
fi

if ((with_aur)); then
    say "Building paru from the AUR (its PKGBUILD runs on this machine, as you)"
    aur=$cache/aur
    if ! git -C "$aur/paru" pull --ff-only --quiet 2>/dev/null; then
        rm -rf -- "$aur/paru"
        git clone --quiet https://aur.archlinux.org/paru.git "$aur/paru"
    fi
    (
        cd "$aur/paru"
        export PKGDEST=$aur/out
        mapfile -t wanted < <(makepkg --packagelist | grep -v -- '-debug-')
        built=1
        # A package from an earlier build is used again only if it can be read to its end.
        for file in "${wanted[@]}"; do bsdtar -tf "$file" &>/dev/null || built=0; done
        ((built)) || makepkg --force --syncdeps --cleanbuild --noconfirm
        mkdir -p "$medium/aur"
        cp -- "${wanted[@]}" "$medium/aur/"
        repo-add --quiet "$medium/aur/crucible-aur.db.tar.gz" "$medium"/aur/*.pkg.tar.*
    )
    rm -f -- "$medium"/aur/crucible-aur.files*
fi

[[ -z $config ]] || cp -- "$config" "$medium/config.toml"

say "Building the ISO"
sudo rm -rf -- "$work"
# mkarchiso turns its iso/ directory into the filesystem of the stick.
sudo mkdir -p "$work/iso/crucible"
sudo cp -r --reflink=auto --no-preserve=ownership -- "$medium/." "$work/iso/crucible/"
sudo mkarchiso -v -w "$work" -o "$out" "$profile"
sudo rm -rf -- "$work"

iso=$(find "$out" -maxdepth 1 -name 'crucible-*.iso' -printf '%T@ %p\n' | sort -n | tail -n1 | cut -d' ' -f2-)
sudo chown "$(id -u):$(id -g)" "$iso"
say "Done: $iso ($(du -h -- "$iso" | cut -f1))"
