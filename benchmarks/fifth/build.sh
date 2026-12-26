#!/bin/bash
set -eu
cd /tmp
echo 'int main(void){return 0;}' >stub.c
printf "#define RAYMATH_IMPLEMENTATION\n#include \"/tmp/raylib/src/raymath.h\"\n" >ray.c
printf '#include <stdint.h>\ntypedef int16_t spx_int16_t; typedef int32_t spx_int32_t; typedef uint16_t spx_uint16_t; typedef uint32_t spx_uint32_t;\n' >speexdsp/include/speex/speexdsp_config_types.h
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
  ray) $c $flags -E /tmp/ray.c > ray.i;;
  speex) for i in resample filterbank fftwrap smallft preprocess mdf jitter; do
     $c $flags -DEXPORT= -DFLOATING_POINT -DUSE_SMALLFT -I/tmp/speexdsp/include -E /tmp/speexdsp/libspeexdsp/$i.c > $i.i
  done;;
  esac
  $link $flags -no-pie *.i* stub.o -o ref -lm
  ${pre}strip --strip-all -o input ref
}
export -f build
for a in x64 arm64; do for c in gcc clang; do for o in 0 2 s; do for p in ray speex; do echo $a $c $o $p; done; done; done; done | xargs -P3 -n4 bash -ec 'build "$@"' _
