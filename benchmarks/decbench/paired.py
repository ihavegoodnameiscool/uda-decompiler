"""Compare two complete local runs with IDA on metrics available to all three."""

import json
import sys
from pathlib import Path

from compare import index


def load(path):
    return json.loads(Path(path).read_text())


def main():
    baseline = Path(sys.argv[1])
    old, new = index(baseline), index(Path("."))
    if old.keys() != new.keys() or len(old) != 250:
        raise ValueError("Expected identical complete target sets")
    for file in ["functions.json", "function_results.json", "manifest.json"]:
        if (baseline / file).read_bytes() != Path(file).read_bytes():
            raise ValueError(f"Dataset mismatch in {file}")
    source = load("function_results.json")
    kit = load("functions.json")["private"]
    files = load("results/results.json")["results"]
    ref = {
        (g["project"], g["opt_level"], g["binary"], f["function"]): f["values"].get(
            "ida", {}
        )
        for g in source["groups"]
        for f in g["functions"]
    }
    exact = source["perfect_values"]
    rows = []
    for key in sorted(old):
        file, name = key
        binary = files[file]["binary"]
        b = kit[binary]
        ida = ref[b["project"], b["opt"], b["binary"], name]
        available = sorted(
            exact.keys() & old[key].keys() & new[key].keys() & ida.keys()
        )
        if not available:
            continue

        def perfect(v, metrics=available):
            return [k for k in metrics if v[k] == exact[k]]

        rows.append(
            {
                "file": file,
                "function": name,
                "architecture": b["format"],
                "ida_exact": perfect(ida),
                "previous_exact": perfect(old[key]),
                "current_exact": perfect(new[key]),
                "shared": {
                    k: {"previous": old[key][k], "current": new[key][k], "ida": ida[k]}
                    for k in available
                },
            }
        )
    focus = [r for r in rows if r["ida_exact"] and not r["previous_exact"]]
    report = {
        "shared_functions": len(rows),
        "previous": sum(bool(r["previous_exact"]) for r in rows),
        "current": sum(bool(r["current_exact"]) for r in rows),
        "ida": sum(bool(r["ida_exact"]) for r in rows),
        "focus_count": len(focus),
        "recovered": sum(bool(r["current_exact"]) for r in focus),
        "functions": focus,
    }
    Path("paired.json").write_text(json.dumps(report, indent=2) + "\n")
    print({k: v for k, v in report.items() if k != "functions"})
    for r in focus:
        print(
            r["function"],
            r["current_exact"],
            " ".join(
                f"{m} {v['previous']:.2f}->{v['current']:.2f}"
                for m, v in r["shared"].items()
                if v["previous"] != v["current"]
            ),
        )


if __name__ == "__main__":
    main()
