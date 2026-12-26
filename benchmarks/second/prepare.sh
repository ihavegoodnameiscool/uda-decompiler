#!/bin/bash
# From a clean target subdirectory, using the existing holdout compiler image.
set -euo pipefail
B=../../benchmarks/second
curl -fsSL https://codeload.github.com/richgel999/miniz/tar.gz/refs/tags/3.0.2 -o miniz.tgz
curl -fsSL https://codeload.github.com/libexpat/libexpat/tar.gz/refs/tags/R_2_6_4 -o expat.tgz
curl -fsSL https://codeload.github.com/google/double-conversion/tar.gz/refs/tags/v3.3.0 -o double.tgz
shasum -a 256 -c "$B/sources.sha256"
docker run --rm -d --name uda-second --network none --user 65534:65534 --read-only --tmpfs /tmp:rw,noexec,nosuid,size=2000m --cap-drop ALL uda-matrix:local sleep infinity
trap 'docker stop -t 1 uda-second' EXIT
for p in miniz expat double; do
 docker exec -i uda-second sh -ec "mkdir /tmp/$p; cd /tmp/$p; tar xzf - --strip-components=1 --no-same-owner" <"$p.tgz"
done
docker exec -i uda-second bash <"$B/build.sh"
docker exec uda-second sh -c 'cd /tmp/out; tar cf - */ref */input */*.i*'|tar xf -
/tmp/uda-db-env/bin/python ../../benchmarks/holdout/select_matrix.py
