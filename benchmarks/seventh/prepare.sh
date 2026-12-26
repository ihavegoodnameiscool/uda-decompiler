#!/bin/bash
# From a clean target subdirectory, using the existing holdout compiler image.
set -euo pipefail
B=../../benchmarks/seventh
for p in antirez/sds/5347739b1581fcba74fd5cab1fc21d2aef317d71 rgamble/libcsv/b1d5212831842ee5869d99bc208a21837e4037d5; do
 f="$(basename "${p%/*}")-pinned.tgz"
 test -f "$f" || curl -fsSL --retry 2 "https://codeload.github.com/${p%/*}/tar.gz/${p##*/}" -o "$f"
done
grep pinned "$B/sources.sha256" | shasum -a 256 -c -
docker run --rm -d --name uda-seventh --network none --user 65534:65534 --read-only --tmpfs /tmp:rw,noexec,nosuid,size=2000m --cap-drop ALL uda-matrix:local sleep infinity
trap 'docker stop -t 1 uda-seventh' EXIT
for p in sds libcsv; do
 docker exec -i uda-seventh sh -ec "mkdir /tmp/$p; cd /tmp/$p; tar xzf - --strip-components=1 --no-same-owner" <"$p-pinned.tgz"
done
docker exec -i uda-seventh bash <"$B/build.sh"
docker exec uda-seventh sh -c 'cd /tmp/out; tar cf - */ref */input */*.i*'|tar xf -
/tmp/uda-db-env/bin/python ../../benchmarks/holdout/select_matrix.py
