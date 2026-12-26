#!/bin/bash
# Run from the prepared directory with the prior build in baseline and candidate in uda.
set -eu
P=/tmp/uda-db-env/bin/python
B=../../benchmarks
cmp manifest.json "$B/seventh/manifest.json"
shasum -a256 baseline uda manifest.json
"$P" "$B/holdout/run.py" ida
"$P" "$B/holdout/run.py" old --baseline
"$P" "$B/holdout/run.py" uda
"$P" "$B/holdout/check_exports.py" >syntax.log &
syntax=$!
"$P" "$B/holdout/score_matrix.py" >score.log
wait "$syntax"
"$P" "$B/fresh/verify.py" --second
