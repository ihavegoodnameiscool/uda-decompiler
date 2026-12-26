#!/bin/bash
set -eu
cd /tmp
echo 'int main(void){return 0;}' >stub.c
echo '#define MINIZ_EXPORT' > miniz/miniz_export.h
cat >expat/expat/lib/expat_config.h <<'CONFIG'
#define BYTEORDER 1234
#define XML_GE 1
#define XML_DTD 1
#define XML_NS 1
#define XML_CONTEXT_BYTES 1024
#define HAVE_GETRANDOM 1
#define HAVE_UNISTD_H 1
CONFIG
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
  miniz) for i in /tmp/miniz/miniz*.c; do $c $flags -E "$i" > $(basename "$i" .c).i; done;;
  expat) for i in xmlparse xmlrole xmltok; do $c $flags -I/tmp/expat/expat/lib -E /tmp/expat/expat/lib/$i.c > $i.i; done;;
  double) for i in /tmp/double/double-conversion/*.cc; do $cpp $flags -std=c++17 -I/tmp/double -E "$i" > $(basename "$i" .cc).ii; done; link="$cpp -std=c++17";;
  esac
  $link $flags -no-pie *.i* stub.o -o ref -lm
  ${pre}strip --strip-all -o input ref
}
export -f build
for a in x64 arm64; do for c in gcc clang; do for o in 0 2 s; do for p in miniz expat double; do echo $a $c $o $p; done; done; done; done | xargs -P3 -n4 bash -ec 'build "$@"' _
