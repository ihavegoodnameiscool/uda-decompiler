"""Cross-check decoded instruction sizes and direct targets in the ARM sample."""

import json
import subprocess
import sys
from collections import Counter
from pathlib import Path

import capstone as cs
from elftools.elf.elffile import ELFFile


def main():
    kit, uda = (Path(s).resolve() for s in sys.argv[1:3])
    root = (kit / "binaries").resolve()
    counts = Counter()
    for row in map(json.loads, Path("output.jsonl").read_text().splitlines()):
        path = (root / row["binary"]).resolve()
        if path.parent != root:
            raise ValueError(path)
        # Native C has no ABI banner. Use the ELF class and machine.
        with path.open("rb") as stream:
            if stream.read(5) != b"\x7fELF\x01":
                continue
            stream.seek(0)
            if ELFFile(stream).header.e_machine != "EM_ARM":
                continue
        counts["functions"] += 1
        data = json.loads(
            subprocess.check_output([uda, "--json", path, "decompile", row["address"]])
        )
        with path.open("rb") as stream:
            elf = ELFFile(stream)
            attrs = elf.get_section_by_name(".ARM.attributes")
            micro = attrs is not None and b"\x07M" in attrs.data()
            mode = cs.CS_MODE_ARM
            if micro:
                mode = cs.CS_MODE_THUMB | cs.CS_MODE_MCLASS
            elif elf.header.e_entry & 1:
                mode = cs.CS_MODE_THUMB
            decoder = cs.Cs(cs.CS_ARCH_ARM, mode)
            decoder.detail = True
            for block in data["graph"]["blocks"]:
                for i in block["instructions"]:
                    pc = i["address"]
                    stream.seek(next(elf.address_offsets(pc)))
                    ins = next(decoder.disasm(stream.read(4), pc), None)
                    if not ins or pc + ins.size != i["next"]:
                        raise ValueError((path, hex(pc), "length"))
                    counts["instructions"] += 1
                    if not (ins.group(cs.CS_GRP_JUMP) or ins.group(cs.CS_GRP_CALL)):
                        continue
                    if not ins.operands or ins.operands[-1].type != cs.CS_OP_IMM:
                        continue
                    counts["direct_transfers"] += 1
                    flow = i["flow"]
                    if not isinstance(flow, dict) or ins.operands[-1].imm not in (
                        flow.get("Jump"),
                        flow.get("Tail"),
                        flow.get("Call"),
                        flow.get("If", [0, None])[1],
                    ):
                        raise ValueError((path, hex(pc), ins.op_str, flow))
    if counts["functions"] == 0:
        raise ValueError("No ARM functions checked")
    print(dict(counts))


if __name__ == "__main__":
    main()
