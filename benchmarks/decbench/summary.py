"""Report exact matches, including scorer coverage and paired comparisons."""

import json
import sys
from collections import Counter
from pathlib import Path


def load(path):
    return json.loads(Path(path).read_text())


def main():
    kit = load(Path(sys.argv[1]) / "functions.json")
    targets = {(b, a) for b, addresses in kit["public"].items() for a in addresses}
    published = load("function_results.json")
    perfect = published["perfect_values"]
    names = {
        (g["project"], g["opt_level"], g["binary"], f["function"]): f["values"]
        for g in published["groups"]
        for f in g["functions"]
    }
    assert len(names) == len(targets) == 250

    def counts(rows):
        return {
            "metrics": {
                k: {
                    "available": sum(k in v for v in rows.values()),
                    "perfect": sum(v.get(k) == p for v in rows.values()),
                }
                for k, p in perfect.items()
            },
            "union": sum(
                any(v.get(k) == p for k, p in perfect.items()) for v in rows.values()
            ),
        }

    def local(folder):
        raw = list(map(json.loads, (folder / "output.jsonl").read_text().splitlines()))
        assert (
            len(raw) == len(targets)
            and {(r["binary"], r["address"]) for r in raw} == targets
        )
        data = load(folder / "results/results.json")["results"]
        files = set()
        rows = {}
        warnings = []
        for record in map(
            json.loads, (folder / "scores.jsonl").read_text().splitlines()
        ):
            f = record["file"]
            assert f not in files
            files.add(f)
            identity = kit["private"][data[f]["binary"]]
            warnings.extend(record["warnings"])
            for n, v in record["values"].items():
                key = (identity["project"], identity["opt"], identity["binary"], n)
                assert key in names and key not in rows, key
                rows[key] = v
        assert files == set(data)
        good = [r for r in raw if r["status"] == 0 and r["stdout"].strip()]
        by_arch = {}
        for arch in sorted({x["format"] for x in kit["private"].values()}):
            group = [
                r["stdout"]
                for r in good
                if kit["private"][r["binary"]]["format"] == arch
            ]
            by_arch[arch] = {
                "outputs": len(group),
                "clean": sum("// warning:" not in s for s in group),
                "warnings": dict(
                    Counter(
                        w
                        for s in group
                        for w in {
                            line.removeprefix("// warning: ")
                            .split(" at 0x")[0]
                            .lstrip("0123456789 ")
                            for line in s.splitlines()
                            if line.startswith("// warning: ")
                        }
                    )
                ),
            }
        stats = dict(
            counts(rows),
            outputs=len(good),
            clean=sum("// warning:" not in r["stdout"] for r in good),
            compiled=sum(bool(v.get("compiled")) for v in rows.values()),
            by_arch=by_arch,
            scorer_warnings=warnings,
        )
        return stats, rows

    result = {"targets": len(targets)}
    result["uda"], current = local(Path("."))
    if len(sys.argv) > 2:
        result["previous"], prior = local(Path(sys.argv[2]))
        result["current_on_previous_scored_targets"] = counts(
            {k: current.get(k, {}) for k in prior}
        )
        changes = {}
        for metric, best in perfect.items():
            pairs = [
                (prior[n][metric], current[n][metric])
                for n in prior
                if metric in prior[n] and metric in current.get(n, {})
            ]
            changes[metric] = {
                "paired": len(pairs),
                "previous_mean": sum(a for a, _ in pairs) / len(pairs)
                if pairs
                else None,
                "current_mean": sum(b for _, b in pairs) / len(pairs)
                if pairs
                else None,
                "gained_perfect": sum(a != best and b == best for a, b in pairs),
                "lost_perfect": sum(a == best and b != best for a, b in pairs),
                "improved": sum(abs(a - best) > abs(b - best) for a, b in pairs),
                "regressed": sum(abs(a - best) < abs(b - best) for a, b in pairs),
            }
        result["current_on_previous_scored_targets"]["changes"] = changes
    for backend in ("ida", "binja", "angr"):
        ref = {n: v.get(backend, {}) for n, v in names.items()}
        result[backend] = counts(ref)
        paired = {}
        for k, p in perfect.items():
            common = [n for n in names if k in ref[n] and k in current.get(n, {})]
            paired[k] = {
                "common": len(common),
                "uda_perfect": sum(current[n][k] == p for n in common),
                "reference_perfect": sum(ref[n][k] == p for n in common),
            }
        result[backend]["paired_with_uda"] = paired
        # Use only metrics present on both sides for each function.
        shared = {}
        for key in names:
            metrics = set(perfect) & current.get(key, {}).keys() & ref[key].keys()
            if metrics:
                shared[key] = tuple(
                    any(side[key][k] == perfect[k] for k in metrics)
                    for side in (current, ref)
                )
        result[backend]["paired_union"] = {
            "common": len(shared),
            "both": sum(a and b for a, b in shared.values()),
            "uda_only": sum(a and not b for a, b in shared.values()),
            "reference_only": sum(b and not a for a, b in shared.values()),
        }
    Path("summary.json").write_text(json.dumps(result, indent=2) + "\n")
    for key, x in result.items():
        if isinstance(x, dict):
            print(key, x["metrics"], "union", x["union"])


if __name__ == "__main__":
    main()
