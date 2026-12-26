#!/bin/bash
set -eu
export PATH="$PWD/../decbench-v2/tools:/tmp/uda-db-env/bin:$PATH"
cp ../blind-v1/manifest.json .
cp ../holdout/uda .
for b in json0 json2 lua0 lua2 lz0 lz2; do
 mkdir -p "$b"
 for f in ../blind-v1/"$b"/{ref,input,addresses,*.i,ida.scores.json}; do ln "$f" "$b/"; done
 if [ -d ../blind-v1/"$b"/assist ]; then mkdir "$b/assist"; cp ../blind-v1/"$b"/auto.scores.json "$b/"; fi
done
python ../../benchmarks/holdout/run.py uda
printf '%s\n' json0 json2 lua0 lua2 lz0 lz2 | xargs -P2 -n1 sh -c 'python ../../benchmarks/blind/score.py "$1" uda >"$1/uda.log" 2>&1' _
python ../../benchmarks/blind/report.py >summary 2>report.log
