"""Run only UDA against the kit's public targets, without executing any sample."""

import concurrent.futures
import json
import subprocess
import sys
from pathlib import Path


def main():
    kit, uda = (Path(s).resolve() for s in sys.argv[1:3])
    public = json.loads((kit / "functions.json").read_text())["public"]
    root = (kit / "binaries").resolve()

    def run(job):
        b, a = job
        path = (root / b).resolve()
        if path.parent != root or path.name != b or int(a, 16) < 0:
            raise ValueError(job)
        try:
            p = subprocess.run(
                [uda, path, "decompile", a, *sys.argv[3:]],
                capture_output=True,
                text=True,
                timeout=45,
                check=False,
            )
            return {
                "binary": b,
                "address": a,
                "status": p.returncode,
                "native_c": "--c" in sys.argv[3:],
                "stdout": p.stdout,
                "stderr": p.stderr,
            }
        except subprocess.TimeoutExpired:
            return {
                "binary": b,
                "address": a,
                "status": "timeout",
                "stdout": "",
                "stderr": "45 second timeout",
            }

    jobs = [(b, a) for b, addresses in public.items() for a in addresses]
    tmp = Path("output.jsonl.tmp")
    with concurrent.futures.ThreadPoolExecutor(6) as pool, tmp.open("w") as out:
        for row in pool.map(run, jobs):
            print(json.dumps(row), file=out)
    tmp.replace("output.jsonl")


if __name__ == "__main__":
    main()
