#!/bin/bash
# From a clean target subdirectory, using the existing holdout compiler image.
set -euo pipefail
B=../../benchmarks/fresh
curl -fsSL https://sourceware.org/pub/bzip2/bzip2-1.0.8.tar.gz -o bz.tgz
curl -fsSL https://codeload.github.com/madler/zlib/tar.gz/refs/tags/v1.3.1 -o zlib.tgz
curl -fsSL https://codeload.github.com/open-source-parsers/jsoncpp/tar.gz/refs/tags/1.9.6 -o jsoncpp.tgz
shasum -a 256 -c "$B/sources.sha256"
docker run --rm -d --name uda-fresh --network none --user 65534:65534 --read-only --tmpfs /tmp:rw,noexec,nosuid,size=2000m --cap-drop ALL uda-matrix:local sleep infinity
trap 'docker stop -t 1 uda-fresh' EXIT
for p in bz zlib jsoncpp; do
 docker exec -i uda-fresh sh -ec "mkdir /tmp/$p; cd /tmp/$p; tar xzf - --strip-components=1 --no-same-owner" <"$p.tgz"
done
docker exec -i uda-fresh bash <"$B/build.sh"
docker exec uda-fresh sh -c 'cd /tmp/out; tar cf - */ref */input */*.i*'|tar xf -
/tmp/uda-db-env/bin/python ../../benchmarks/holdout/select_matrix.py
