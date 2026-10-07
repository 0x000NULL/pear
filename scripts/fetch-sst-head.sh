#!/bin/sh
# Fetch the head of every SingleStepTests/ARM7TDMI file (enough for the first 1000 tests each)
# at the pinned commit, into <tests dir>/ARM7TDMI-head/v1. CI uses this instead of the ~1.9 GB
# clone; pear-test/tests/singlestep.rs runs the first 1000 tests of each file.
#   sh scripts/fetch-sst-head.sh <tests dir>
# Fails if any file comes back shorter than requested (a silent truncation must not pass; the
# harness also requires 1000 complete tests per file).
set -eu
HERE="$(cd "$(dirname "$0")" && pwd)"
SHA="$(head -n 1 "$HERE/sst-pin.txt" | tr -d '\r\n ')"
BYTES=600000   # the largest file needs 511648 bytes for its first 1000 tests
OUT="$1/ARM7TDMI-head/v1"
mkdir -p "$OUT"
n=0
while IFS= read -r f || [ -n "$f" ]; do
    f="$(printf '%s' "$f" | tr -d '\r')"
    [ -n "$f" ] || continue
    url="https://raw.githubusercontent.com/SingleStepTests/ARM7TDMI/$SHA/v1/$f"
    curl -sSfL --retry 3 -r "0-$((BYTES - 1))" -o "$OUT/$f" "$url"
    got="$(wc -c < "$OUT/$f" | tr -d ' ')"
    if [ "$got" -ne "$BYTES" ]; then
        echo "fetch-sst-head: $f: got $got bytes, expected $BYTES" >&2
        exit 1
    fi
    n=$((n + 1))
done < "$HERE/sst-files.txt"
echo "fetch-sst-head: $n files at $SHA ($BYTES bytes each) -> $OUT"
