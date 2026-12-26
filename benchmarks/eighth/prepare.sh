#!/bin/bash
# From a clean target subdirectory, using the existing holdout compiler image.
set -euo pipefail
B=../../benchmarks/eighth
for p in JuliaStrings/utf8proc/f72a4023617e2d879f2ca93086fd02bc7e3149fe tomolt/libschrift/20820ee2fa2f1cec2b1c60d87f149909e47b2e33; do
 f="$(basename "${p%/*}")-pinned.tgz"
 test -f "$f" || curl -fsSL --retry 2 "https://codeload.github.com/${p%/*}/tar.gz/${p##*/}" -o "$f"
done
grep pinned "$B/sources.sha256" | shasum -a 256 -c -
docker run --rm -d --name uda-eighth --network none --user 65534:65534 --read-only --tmpfs /tmp:rw,noexec,nosuid,size=2000m --cap-drop ALL uda-matrix:local sleep infinity
trap 'docker stop -t 1 uda-eighth' EXIT
for p in utf8proc libschrift; do
 docker exec -i uda-eighth sh -ec "mkdir /tmp/$p; cd /tmp/$p; tar xzf - --strip-components=1 --no-same-owner" <"$p-pinned.tgz"
done
docker exec -i uda-eighth bash <"$B/build.sh"
docker exec uda-eighth sh -c 'cd /tmp/out; tar cf - */ref */input */*.i*'|tar xf -
/tmp/uda-db-env/bin/python ../../benchmarks/holdout/select_matrix.py
