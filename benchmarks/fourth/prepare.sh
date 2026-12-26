#!/bin/bash
# From a clean target subdirectory, using the existing holdout compiler image.
set -euo pipefail
B=../../benchmarks/fourth
for p in mborgerding/kissfft/131.1.0 recastnavigation/recastnavigation/v1.6.0 libjpeg-turbo/libjpeg-turbo/3.0.4; do
 f="$(basename "${p%/*}").tgz"
 test -f "$f" || curl -fsSL --retry 2 "https://codeload.github.com/${p%/*}/tar.gz/refs/tags/${p##*/}" -o "$f"
done
shasum -a 256 -c "$B/sources.sha256"
docker run --rm -d --name uda-fourth --network none --user 65534:65534 --read-only --tmpfs /tmp:rw,noexec,nosuid,size=2000m --cap-drop ALL uda-matrix:local sleep infinity
trap 'docker stop -t 1 uda-fourth' EXIT
for p in kissfft recastnavigation libjpeg-turbo; do
 docker exec -i uda-fourth sh -ec "mkdir /tmp/$p; cd /tmp/$p; tar xzf - --strip-components=1 --no-same-owner" <"$p.tgz"
done
docker exec -i uda-fourth bash <"$B/build.sh"
docker exec uda-fourth sh -c 'cd /tmp/out; tar cf - */ref */input */*.i*'|tar xf -
/tmp/uda-db-env/bin/python ../../benchmarks/holdout/select_matrix.py
