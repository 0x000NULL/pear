#!/usr/bin/env bash
# The speed gate (M6 exit, re-run for each release): `pear --bench` on the 12 bench rows, best of
# two runs. Each row runs from a cold boot to a fixed frame with its input script and must end on
# the expected frame hash (the core is deterministic, so the hash is the same on every machine).
# Gate, on the better of the two runs: fps >= 59.83 and p99 <= 16.7 ms (the 99th percentile frame
# time over frames 61..N); worst and worst60 are reported, not gated. Exit 1 on any hash mismatch
# or gate failure.
#
#   scripts/bench.sh PEAR_ROMS [PEAR]   # PEAR_ROMS: the folder of commercial dumps;
#                                       # PEAR: the binary (default target/release/pear)
#
# Build first: cargo build --release -p pear-frontend
set -euo pipefail
roms="${1:?usage: scripts/bench.sh PEAR_ROMS [PEAR]}"
cd "$(dirname "$0")/.."
pear="${2:-target/release/pear}"
[ -x "$pear" ] || pear="$pear.exe"
[ -x "$pear" ] || { echo "no pear binary at ${2:-target/release/pear}: build it first" >&2; exit 2; }

# name | frames | input script ("-" for none) | ROM | expected hash
rows=(
  "JFA|3000|tests/inputs/jfa-touch.toml|Phoenix Wright - Ace Attorney - Justice for All (USA).nds|6b1e9967c73a389d"
  "Diamond|3000|tests/inputs/diamond-save.toml|Pokemon - Diamond Version (USA) (Rev 5).nds|37b94556a7726629"
  "NSMB|3600|tests/inputs/nsmb-save.toml|New Super Mario Bros. (USA, Australia).nds|16410ddc74d61b82"
  "Layton|900|-|Professor Layton and the Curious Village (USA, Australia).nds|addfae961ce3a1c3"
  "DualStrike|1450|tests/inputs/start-a-touch.toml|Advance Wars - Dual Strike (USA, Australia).nds|6eb9fa42c588548f"
  "Edgeworth|1500|tests/inputs/edgeworth.toml|Ace Attorney Investigations - Miles Edgeworth (USA).nds|747c1440f65e1368"
  "NSMB-1-1|5190|tests/inputs/nsmb-play.toml|New Super Mario Bros. (USA, Australia).nds|3c9eb5c11d266eac"
  "Diamond-ow|11000|tests/inputs/diamond-save.toml|Pokemon - Diamond Version (USA) (Rev 5).nds|adec0e29b3a268c7"
  "DoR-map|1450|tests/inputs/start-a-touch.toml|Advance Wars - Days of Ruin (USA) (En,Fr,Es).nds|eae5c71a7ff2846b"
  "JFA-court|20000|tests/inputs/jfa-touch.toml|Phoenix Wright - Ace Attorney - Justice for All (USA).nds|bb7bc07dd56f136a"
  "MKDS-race|3900|tests/inputs/mkds-race.toml|Mario Kart DS (USA, Australia) (En,Fr,De,Es,It).nds|09802a294301232b"
  "MPH-room|8600|tests/inputs/mph-play.toml|Metroid Prime - Hunters (USA, Australia).nds|30ee83f80e1f26a9"
)

field() { printf '%s\n' "$2" | sed -n "s/.* $1=\([^ ]*\).*/\1/p" | sed 's/ms$//'; }

fail=0
printf '%-11s %8s %9s  %s\n' row fps p99_ms result
for row in "${rows[@]}"; do
  IFS='|' read -r name frames input rom want <<<"$row"
  args=(--bench "$frames")
  [ "$input" = "-" ] || args+=(--input "$input")
  best_fps=0 best_p99=999999 bad=""
  for run in 1 2; do
    if ! line=$("$pear" "${args[@]}" "$roms/$rom"); then
      echo "$name run $run: pear failed" >&2; bad="error"; break
    fi
    echo "  $name run $run: $line" >&2
    got=$(field hash "$line")
    [ "$got" = "$want" ] || bad="hash $got, want $want"
    fps=$(field fps "$line") p99=$(field p99 "$line")
    best_fps=$(awk -v a="$best_fps" -v b="$fps" 'BEGIN { print (b > a) ? b : a }')
    best_p99=$(awk -v a="$best_p99" -v b="$p99" 'BEGIN { print (b < a) ? b : a }')
  done
  if [ -z "$bad" ] && ! awk -v f="$best_fps" -v p="$best_p99" 'BEGIN { exit !(f >= 59.83 && p <= 16.7) }'; then
    bad="gate (fps >= 59.83, p99 <= 16.7)"
  fi
  if [ -z "$bad" ]; then result=PASS; else result="FAIL: $bad"; fail=1; fi
  printf '%-11s %8s %9s  %s\n' "$name" "$best_fps" "$best_p99" "$result"
done
[ "$fail" = 0 ] && echo "bench: PASS" || echo "bench: FAIL"
exit $fail
