#!/bin/sh
# Compile synthetic inputs and syntax check the exported text. No execution.
set -eu
src=$(dirname "$0")/fixtures.c
uda=${1:-target/release/uda}
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
for arch in x86_64-linux-gnu thumbv7m-none-eabi; do
    for opt in 0 2; do
        clang --target="$arch" -ffreestanding -fno-stack-protector -O"$opt" -c "$src" -o "$dir/input.o"
        ld.lld -e weighted "$dir/input.o" -o "$dir/input.elf"
        for name in weighted clamp pick checksum; do
            "$uda" "$dir/input.elf" decompile "$name" --c > "$dir/out.c"
            clang --target="$arch" -std=gnu11 -ffreestanding -fsyntax-only "$dir/out.c"
            echo "$arch -O$opt $name passed"
        done
    done
done

# Strip the symbol table after linking, keeping the linker's unwind records.
# Exercise the complete ELF reader and session index, including the entry.
clang --target=x86_64-linux-gnu -O2 -ffreestanding -fno-stack-protector \
    -fasynchronous-unwind-tables -c "$src" -o "$dir/unwind.o"
ld.lld -e weighted --strip-all "$dir/unwind.o" -o "$dir/stripped.elf"
"$uda" --json "$dir/stripped.elf" functions > "$dir/functions.json"
python3 - "$dir/functions.json" <<'PY'
import json
import sys

with open(sys.argv[1]) as stream:
    rows = sorted(json.load(stream), key=lambda row: row["address"])
assert len(rows) == 4 and all(row["size"] > 0 for row in rows), rows
assert sum(row["source"] == "unwind" for row in rows) == 3
for a, b in zip(rows, rows[1:]):
    assert a["address"] + a["size"] <= b["address"]
print("Stripped ELF recovered four disjoint function ranges")
PY

# The assembler chooses the encodings. Check the lifted destination, source
# and width of every single-precision operation independently of C formatting.
clang --target=thumbv7em-none-eabi -c "$(dirname "$0")/vfp.s" -o "$dir/vfp.o"
ld.lld -e scale "$dir/vfp.o" -o "$dir/vfp.elf"
"$uda" --json "$dir/vfp.elf" decompile scale > "$dir/float.json"
python3 - "$dir/float.json" <<'PY'
import json
import sys

with open(sys.argv[1]) as stream:
    blocks = json.load(stream)["graph"]["blocks"]
effects = [e for b in blocks for i in b["instructions"] for e in i["effects"]]


def reg(name):
    return {"Reg": [name, 32]}


expected = [
    ("s7", reg("r0")),
    ("s14", reg("r1")),
    ("s11", {"Unary": ["vfp_i32_to_f32", reg("s7")]}),
    ("s12", {"Unary": ["vfp_u32_to_f32", reg("s14")]}),
    ("s5", {"Binary": ["vfp_mul_f32", reg("s11"), reg("s12")]}),
    ("s9", {"Binary": ["vfp_div_f32", reg("s5"), reg("s12")]}),
    ("s4", {"Unary": ["vfp_f32_to_i32_rtz", reg("s9")]}),
    ("r0", reg("s4")),
]
assert effects == [{"Set": [dest, 32, expr]} for dest, expr in expected], effects
print("Thumb VFP matched eight register effects")
PY
