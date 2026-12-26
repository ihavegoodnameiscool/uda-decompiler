#!/bin/bash
set -euo pipefail
# Run in a fresh artifact directory with the pinned archives.
for p in lua json lz; do
 docker exec -i uda-db-gcc sh -ec "mkdir /tmp/$p; cd /tmp/$p; tar xzf - --strip-components=1 --no-same-owner" < "$p.tgz"
done
docker exec -i uda-db-gcc sh -e <<'BUILD'
cd /tmp
echo 'int main(void){return 0;}' >stub.c
for p in json lua lz; do
 case "$p" in
 json) files="/tmp/json/cJSON.c /tmp/stub.c";;
 lua) files=$(ls /tmp/lua/src/*.c | grep -v '/luac.c');;
 lz) files="/tmp/lz/lib/lz4.c /tmp/lz/lib/lz4hc.c /tmp/lz/lib/lz4frame.c /tmp/lz/lib/xxhash.c /tmp/stub.c";;
 esac
 for opt in 0 2; do
  (mkdir "$p$opt"; cd "$p$opt"
   x86_64-linux-gnu-gcc -O$opt -g -gdwarf-4 -frecord-gcc-switches -fno-pie -no-pie -save-temps=obj -o ref $files -lm
   x86_64-linux-gnu-strip --strip-all -o input ref)
 done
done
BUILD
docker exec uda-db-gcc sh -c 'cd /tmp; tar cf - *[02]/ref *[02]/input *[02]/*.i' | tar xf -
