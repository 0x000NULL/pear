#!/bin/sh
# Build Pear's own test ROMs (tests/roms/*, MIT) with BlocksDS v1.24.0 at /opt/wonderful: inside
# the image in scripts/blocksds-image.txt (fetch-tests.ps1, through Docker), or after
# scripts/install-blocksds.sh. Both give byte-identical ROMs. CI uses the image: the rolling package
# host no longer serves every pinned package.
#   sh scripts/build-test-roms.sh <tests dir>
# Outputs <tests dir>/built/*.nds.
set -eu
T="$1"
OUT="$T/built"
mkdir -p "$OUT"
BIN="${WONDERFUL_TOOLCHAIN:-/opt/wonderful}/toolchain/gcc-arm-none-eabi/bin"
PATH="$BIN:${BLOCKSDS:-/opt/wonderful/thirdparty/blocksds/core}/tools/ndstool:$PATH"
export PATH

# Pear's own test ROMs (MIT): every tests/roms/<name>/Makefile, built with BlocksDS.
HERE="$(cd "$(dirname "$0")/.." && pwd)"
# tests/roms/common (shared headers) is copied next to each ROM's sources as common/.
for mk in "$HERE"/tests/roms/*/Makefile; do
    [ -f "$mk" ] || continue
    d="$(dirname "$mk")"
    n="$(basename "$d")"
    W="$(mktemp -d)"
    cp -r "$d/." "$W/"
    cp -r "$HERE/tests/roms/common" "$W/common"
    make -C "$W" >/dev/null
    cp "$W/$n.nds" "$OUT/"
    rm -rf "$W"
done
# the built ROMs' licences ship beside them (tests/roms/README.md)
cp "$HERE/tests/roms/NOTICE" "$OUT/NOTICE.txt"
cp "$HERE/tests/roms/LICENSE" "$OUT/LICENSE.txt"
# hello.nds is the mobile apps' golden ROM: its bytes change only with a coordinated re-pin
want="$(cat "$HERE/tests/roms/hello.nds.sha256")"
got="$(sha256sum "$OUT/hello.nds" | cut -d' ' -f1)"
if [ "$got" != "$want" ]; then
    echo "hello.nds sha256 $got, pinned $want (tests/roms/hello.nds.sha256): re-pin with the apps" >&2
    exit 1
fi
ls -l "$OUT"
