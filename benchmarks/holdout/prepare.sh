#!/bin/bash
# Run from a clean target subdirectory. The compiler container has no
# network, host mounts or executable temporary files.
set -euo pipefail
B=../../benchmarks/holdout
for p in yaml/libyaml/0.2.5 leethomason/tinyxml2/10.0.0 zeux/pugixml/v1.14 libtom/libtommath/v1.3.0; do
 curl -fsSL --retry 2 "https://codeload.github.com/${p%/*}/tar.gz/refs/tags/${p##*/}" -o "$(basename "${p%/*}").tgz"
done
shasum -a 256 -c "$B/sources.sha256"
docker run --rm -d --name uda-matrix --network none --user 65534:65534 --read-only --tmpfs /tmp:rw,noexec,nosuid,size=2200m --cap-drop ALL uda-matrix:local sleep infinity
for f in *.tgz; do
 p=${f%.tgz}
 case "$p" in tinyxml2|pugixml|libyaml|libtommath) ;; *) exit 1;; esac
 docker exec -i uda-matrix sh -ec "mkdir /tmp/$p; cd /tmp/$p; tar xzf - --strip-components=1 --no-same-owner" <"$f"
done
docker exec -i uda-matrix bash <"$B/build.sh"
docker exec uda-matrix sh -c 'cd /tmp/out; tar cf - */ref */input */*.i*'|tar xf -
/tmp/uda-db-env/bin/python "$B/select_matrix.py"
cmp manifest.json "$B/manifest.json"
docker stop -t 1 uda-matrix
