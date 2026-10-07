#!/bin/sh
# Install the pinned BlocksDS toolchain (scripts/blocksds-packages.txt) without Docker or
# wf-pacman, for CI. The packages unpack into CACHE_DIR, which is reused while the pin list is
# unchanged, and /opt/wonderful becomes a link to it (the Wonderful binaries load
# /opt/wonderful/lib/ld-musl-x86_64.so.1, so that path is fixed). Needs root (CI's runner
# container is root) and curl, sha256sum, tar, xz.
#   sh scripts/install-blocksds.sh <cache dir>
# Then build with: sh scripts/build-test-roms.sh <tests dir>
set -eu
CACHE="$1"
PINS="$(cd "$(dirname "$0")" && pwd)/blocksds-packages.txt"
STAMP="$CACHE/.pear-pins"

if [ -f "$STAMP" ] && cmp -s "$STAMP" "$PINS"; then
    echo "BlocksDS: cached in $CACHE"
else
    echo "BlocksDS: installing into $CACHE"
    rm -rf "$CACHE"
    mkdir -p "$CACHE"
    DL="$(mktemp -d)"
    grep -v '^#' "$PINS" | while read -r sum url; do
        [ -n "$sum" ] || continue
        f="$DL/pkg.tar.xz"
        curl -fsSL --retry 3 -o "$f" "$url"
        echo "$sum  $f" | sha256sum -c --quiet - || { echo "checksum mismatch: $url" >&2; exit 1; }
        tar -xJf "$f" -C "$CACHE" --exclude .BUILDINFO --exclude .MTREE --exclude .PKGINFO --exclude .INSTALL
        rm -f "$f"
    done
    rm -rf "$DL"
    cp "$PINS" "$STAMP"
fi

# /opt/wonderful -> the cache (a real directory there would be someone else's install).
if [ -e /opt/wonderful ] && [ ! -L /opt/wonderful ]; then
    echo "/opt/wonderful exists and is not a link; refusing to replace it" >&2
    exit 1
fi
mkdir -p /opt
ln -sfn "$CACHE" /opt/wonderful

v="$(cat /opt/wonderful/thirdparty/blocksds/core/version.txt)"
[ "$v" = "v1.24.0" ] || { echo "BlocksDS version $v, expected v1.24.0" >&2; exit 1; }
/opt/wonderful/toolchain/gcc-arm-none-eabi/bin/arm-none-eabi-gcc --version | head -1
echo "BlocksDS $v ready"
