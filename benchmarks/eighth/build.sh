#!/bin/bash
set -eu
cd /tmp
echo 'int main(void){return 0;}' >stub.c
build(){
  arch=$1 cc=$2 o=$3 p=$4
  d=/tmp/out/${arch}_${cc}_${o}_$p
  mkdir -p "$d"; cd "$d"
  pre=; target=
  if [[ $arch = x64 ]]; then pre=x86_64-linux-gnu-; target=--target=x86_64-linux-gnu; fi
  c=${pre}gcc
  if [[ $cc = clang ]]; then c="clang-14 $target"; fi
  flags="-std=c11 -D_POSIX_C_SOURCE=200809L -O$o -g -gdwarf-4 -fno-pie -w"
  $c $flags -c /tmp/stub.c -o stub.o
  link=$c
  $c $flags -E /tmp/$p/${p#lib}.c > $p.i
  $link $flags -no-pie *.i* stub.o -o ref -lm
  ${pre}strip --strip-all -o input ref
}
export -f build
for a in x64 arm64; do for c in gcc clang; do for o in 0 2 s; do for p in utf8proc libschrift; do echo $a $c $o $p; done; done; done; done | xargs -P3 -n4 bash -ec 'build "$@"' _
