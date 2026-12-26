#!/bin/bash
set -eu
export PATH="$PWD/../decbench-v2/tools:/tmp/uda-db-env/bin:$PATH"
for b in json0 json2 lua0 lua2 lz0 lz2; do for t in uda ida; do echo "$b $t"; done; done | xargs -n2 -P4 sh -c 'python ../../benchmarks/blind/score.py "$1" "$2" >"$1/$2.scores.log" 2>&1' _
for b in */assist; do
  python ../../benchmarks/blind/score.py "${b%/*}" ida --auto >"${b%/*}/auto.scores.log" 2>&1
done
