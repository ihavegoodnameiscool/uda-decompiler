#!/bin/bash
# From a clean target subdirectory, using the existing holdout compiler image.
set -euo pipefail
B=../../benchmarks/sixth
for p in kgabis/parson/ec53fb6528b45811df9db0db22cab96a94a96a11 codeplea/tinyexpr/ba2e32bbcc2d1e644a7e132d24c2f542821cabe0; do
 f="$(basename "${p%/*}")-pinned.tgz"
 test -f "$f" || curl -fsSL --retry 2 "https://codeload.github.com/${p%/*}/tar.gz/${p##*/}" -o "$f"
done
grep pinned "$B/sources.sha256" | shasum -a 256 -c -
docker run --rm -d --name uda-sixth --network none --user 65534:65534 --read-only --tmpfs /tmp:rw,noexec,nosuid,size=2000m --cap-drop ALL uda-matrix:local sleep infinity
trap 'docker stop -t 1 uda-sixth' EXIT
for p in parson tinyexpr; do
 docker exec -i uda-sixth sh -ec "mkdir /tmp/$p; cd /tmp/$p; tar xzf - --strip-components=1 --no-same-owner" <"$p-pinned.tgz"
done
docker exec -i uda-sixth bash <"$B/build.sh"
docker exec uda-sixth sh -c 'cd /tmp/out; tar cf - */ref */input */*.i*'|tar xf -
/tmp/uda-db-env/bin/python ../../benchmarks/holdout/select_matrix.py
