#!/bin/bash
# Run from the repository root on macOS. Execute only these local fixtures.
set -euo pipefail
src=benchmarks/ir7/wide
d=$(mktemp -d)
trap 'rm -rf "$d"' EXIT
for opt in 2 s; do
    clang -arch x86_64 -O"$opt" -dynamiclib "$src/reference.c" -o "$d/input.dylib"
    nm "$d/input.dylib" | grep ' T ' | while read -r addr kind name; do
        "$1" "$d/input.dylib" decompile "0x$addr" --c
    done > "$d/export.c"
    for level in 0 2; do
        clang -I"$d" -O"$level" -std=gnu11 -fsanitize=undefined -fno-sanitize-recover=all "$src/check.c" -o "$d/check"
        echo "Source -O$opt, export -O$level"
        "$d/check"
    done
done
