"""Per-function changes for two local evaluations of the same kit."""

import json
import sys
from pathlib import Path


def index(folder):
    result = {}
    for r in map(json.loads, (folder / "scores.jsonl").read_text().splitlines()):
        for name, v in r["values"].items():
            key = (r["file"], name)
            if key in result:
                raise ValueError(key)
            result[key] = v
    return result


def main():
    prev = index(Path(sys.argv[1]))
    curr = index(Path("."))
    if prev.keys() != curr.keys():
        raise ValueError("Target sets differ. Check coverage before comparing scores.")
    changes = []
    for key in sorted(prev):
        metrics = {}
        for k in ("ged", "type_match", "byte_match"):
            a, b = prev[key].get(k), curr[key].get(k)
            if a == b:
                continue
            direction = (
                "coverage"
                if a is None or b is None
                else ("improved" if ((b < a) == (k == "ged")) else "regressed")
            )
            metrics[k] = {"before": a, "after": b, "direction": direction}
        if metrics:
            changes.append({"file": key[0], "function": key[1], "changes": metrics})
    Path("changes.json").write_text(json.dumps(changes, indent=2) + "\n")


if __name__ == "__main__":
    main()
