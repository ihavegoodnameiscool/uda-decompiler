"""Check raw native C separately from DecBench fixups. Never execute any code."""

import concurrent.futures
import json
import subprocess
from pathlib import Path


def check(row):
    key = row["binary"] + "@" + row["address"]
    if not row.get("native_c") or row["status"]:
        return key, "missing native output"
    p = subprocess.run(
        [
            "clang",
            "-std=gnu11",
            "-ffreestanding",
            "-fno-builtin",
            "-fsyntax-only",
            "-x",
            "c",
            "-",
        ],
        input=row["stdout"],
        capture_output=True,
        text=True,
        check=False,
        timeout=30,
    )
    return key, p.stderr if p.returncode else ""


def main():
    rows = list(map(json.loads, Path("output.jsonl").read_text().splitlines()))
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        errors = {key: msg for key, msg in pool.map(check, rows) if msg}
    Path("syntax.json").write_text(json.dumps(errors, indent=2))
    print(f"{len(rows) - len(errors)}/{len(rows)} passed standalone C syntax checking")
    if errors or len(rows) != 250:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
