#!/bin/bash
# From a clean target subdirectory, using the existing holdout compiler image.
set -euo pipefail
B=../../benchmarks/third
for p in xiph/ogg/v1.3.5 ludocode/mpack/v1.1.1 erincatto/box2d/v2.4.1; do
 f="$(basename "${p%/*}").tgz"
 test -f "$f" || curl -fsSL --retry 2 "https://codeload.github.com/${p%/*}/tar.gz/refs/tags/${p##*/}" -o "$f"
done
shasum -a 256 -c "$B/sources.sha256"
docker run --rm -d --name uda-third --network none --user 65534:65534 --read-only --tmpfs /tmp:rw,noexec,nosuid,size=2000m --cap-drop ALL uda-matrix:local sleep infinity
trap 'docker stop -t 1 uda-third' EXIT
for p in ogg mpack box2d; do
 docker exec -i uda-third sh -ec "mkdir /tmp/$p; cd /tmp/$p; tar xzf - --strip-components=1 --no-same-owner" <"$p.tgz"
done
docker exec -i uda-third bash <"$B/build.sh"
docker exec uda-third sh -c 'cd /tmp/out; tar cf - */ref */input */*.i*'|tar xf -
/tmp/uda-db-env/bin/python ../../benchmarks/holdout/select_matrix.py
