#!/bin/bash
set -eu
cd /tmp
echo 'int main(void){return 0;}' >stub.c
sed -E -e 's/@INCLUDE_[A-Z_]+@/1/g' -e 's/@USIZE([0-9]+)@/uint\1_t/g' -e 's/@SIZE([0-9]+)@/int\1_t/g' /tmp/ogg/include/ogg/config_types.h.in >/tmp/ogg/include/ogg/config_types.h
build(){
  arch=$1 cc=$2 o=$3 p=$4
  d=/tmp/out/${arch}_${cc}_${o}_$p
  mkdir -p "$d"; cd "$d"
  pre=; target=
  if [[ $arch = x64 ]]; then pre=x86_64-linux-gnu-; target=--target=x86_64-linux-gnu; fi
  c=${pre}gcc; cpp=${pre}g++
  if [[ $cc = clang ]]; then c="clang-14 $target"; cpp="clang++-14 $target"; fi
  flags="-O$o -g -gdwarf-4 -fno-pie -w"
  $c $flags -c /tmp/stub.c -o stub.o
  link=$c
  case $p in
  ogg) for i in bitwise framing; do $c $flags -I/tmp/ogg/include -E /tmp/ogg/src/$i.c > $i.i; done;;
  mpack) for i in /tmp/mpack/src/mpack/*.c; do $c $flags -E "$i" > $(basename "$i" .c).i; done;;
  box2d) for i in /tmp/box2d/src/*/*.cpp; do $cpp $flags -std=c++14 -I/tmp/box2d/include -I/tmp/box2d/src -E "$i" > $(basename "$i" .cpp).ii; done; link="$cpp -std=c++14";;
  esac
  $link $flags -no-pie *.i* stub.o -o ref -lm
  ${pre}strip --strip-all -o input ref
}
export -f build
for a in x64 arm64; do for c in gcc clang; do for o in 0 2 s; do for p in ogg mpack box2d; do echo $a $c $o $p; done; done; done; done | xargs -P3 -n4 bash -ec 'build "$@"' _
