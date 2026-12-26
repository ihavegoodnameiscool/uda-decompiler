#!/bin/bash
set -eu
cd /tmp
echo 'int main(void){return 0;}' >stub.c
for i in /tmp/libtommath/bn*.c; do echo "#include \"$i\""; done > math.c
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
  yaml) for i in /tmp/libyaml/src/*.c; do $c $flags -I/tmp/libyaml/include '-DYAML_VERSION_STRING="0.2.5"' -DYAML_VERSION_MAJOR=0 -DYAML_VERSION_MINOR=2 -DYAML_VERSION_PATCH=5 -E "$i" > $(basename "$i" .c).i; done;;
  math) $c $flags -E /tmp/math.c > math.i;;
  tiny) $cpp $flags -E /tmp/tinyxml2/tinyxml2.cpp > tiny.ii; link=$cpp;;
  pugi) $cpp $flags -E /tmp/pugixml/src/pugixml.cpp > pugi.ii; link=$cpp;;
  esac
  $link $flags -no-pie *.i* stub.o -o ref -lm
  ${pre}strip --strip-all -o input ref
}
export -f build
for a in x64 arm64; do for c in gcc clang; do for o in 0 1 2 3 s; do for p in yaml math tiny pugi; do if [[ $c = clang && $o = 0 && $p = math ]]; then continue; fi; echo $a $c $o $p; done; done; done; done | xargs -P3 -n4 bash -ec 'build "$@"' _
