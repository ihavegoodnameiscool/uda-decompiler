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
  c=${pre}gcc; cpp=${pre}g++
  if [[ $cc = clang ]]; then c="clang-14 $target"; cpp="clang++-14 $target"; fi
  flags="-O$o -g -gdwarf-4 -fno-pie -w"
  $c $flags -c /tmp/stub.c -o stub.o
  link=$c
  case $p in
  bz) for i in blocksort huffman crctable randtable compress decompress bzlib; do $c $flags -E /tmp/bz/$i.c > $i.i; done;;
  zlib) for i in /tmp/zlib/*.c; do $c $flags -DHAVE_UNISTD_H -E "$i" > $(basename "$i" .c).i; done;;
  jsoncpp) for i in /tmp/jsoncpp/src/lib_json/*.cpp; do $cpp $flags -std=c++17 -I/tmp/jsoncpp/include -E "$i" > $(basename "$i" .cpp).ii; done; link="$cpp -std=c++17";;
  esac
  $link $flags -no-pie *.i* stub.o -o ref -lm
  ${pre}strip --strip-all -o input ref
}
export -f build
for a in x64 arm64; do for c in gcc clang; do for o in 0 2 s; do for p in bz zlib jsoncpp; do echo $a $c $o $p; done; done; done; done | xargs -P3 -n4 bash -ec 'build "$@"' _
