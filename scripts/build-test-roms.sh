#!/bin/sh
# Build Pear's own test ROMs (tests/roms/*, MIT), inside the BlocksDS image (scripts/blocksds-image.txt).
#   sh scripts/build-test-roms.sh <tests dir>
# Outputs <tests dir>/built/*.nds. Run from fetch-tests.ps1 (Docker) or CI (container job).
set -eu
T="$1"
OUT="$T/built"
mkdir -p "$OUT"
BIN="${WONDERFUL_TOOLCHAIN:-/opt/wonderful}/toolchain/gcc-arm-none-eabi/bin"
PATH="$BIN:${BLOCKSDS:-/opt/wonderful/thirdparty/blocksds/core}/tools/ndstool:$PATH"
export PATH

# Pear's own test ROMs (MIT): every tests/roms/<name>/Makefile, built with BlocksDS.
HERE="$(cd "$(dirname "$0")/.." && pwd)"
for mk in "$HERE"/tests/roms/*/Makefile; do
    [ -f "$mk" ] || continue
    d="$(dirname "$mk")"
    n="$(basename "$d")"
    W="$(mktemp -d)"
    cp -r "$d/." "$W/"
    make -C "$W" >/dev/null
    cp "$W/$n.nds" "$OUT/"
    rm -rf "$W"
done
ls -l "$OUT"
