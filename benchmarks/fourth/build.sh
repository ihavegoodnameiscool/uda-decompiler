#!/bin/bash
set -eu
cd /tmp
echo 'int main(void){return 0;}' >stub.c
cd /tmp/libjpeg-turbo
printf '%s\n' '#define JPEG_LIB_VERSION 62' '#define BITS_IN_JSAMPLE 8' '#define LIBJPEG_TURBO_VERSION_NUMBER 3000004' >jconfig.h
printf '%s\n' '#define INLINE inline' '#define HIDDEN' '#define SIZEOF_SIZE_T 8' '#define HAVE_BUILTIN_CTZL 1' '#define FALLTHROUGH' >jconfigint.h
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
  jpeg) for i in jfdctflt jfdctfst jfdctint jidctflt jidctfst jidctint jidctred jutils; do $c $flags -E /tmp/libjpeg-turbo/$i.c > $i.i; done;;
  kiss) for i in /tmp/kissfft/*.c; do $c $flags -E "$i" > $(basename "$i" .c).i; done;;
  recast) for i in /tmp/recastnavigation/Recast/Source/*.cpp; do $cpp $flags -std=c++14 -I/tmp/recastnavigation/Recast/Include -E "$i" > $(basename "$i" .cpp).ii; done; link="$cpp -std=c++14";;
  esac
  $link $flags -no-pie *.i* stub.o -o ref -lm
  ${pre}strip --strip-all -o input ref
}
export -f build
for a in x64 arm64; do for c in gcc clang; do for o in 0 2 s; do for p in kiss jpeg recast; do echo $a $c $o $p; done; done; done; done | xargs -P3 -n4 bash -ec 'build "$@"' _
