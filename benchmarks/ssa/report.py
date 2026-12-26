"""Audit paired FP replays and summarize the frozen graph scores."""
import csv
from collections import Counter
from pathlib import Path
import importlib.util

base = Path(__file__).resolve().parent
# Keep the previous study's definition of a perfect graph match.
spec = importlib.util.spec_from_file_location("paired", base.parent / "fourth/report.py")
paired = importlib.util.module_from_spec(spec)
spec.loader.exec_module(paired)


def main():
    changes = Counter()
    distances = []
    previous = paired.suites
    paired.suites = {name: base / (name + ".csv") for name in previous}
    paired.base = base
    for name, path in previous.items():
        prior = {paired.key(row): row for row in paired.read(path)}
        current = paired.read(paired.suites[name])
        assert len(prior) == len(current)
        for row in current:
            old = prior[paired.key(row)]
            if row['uda_ged'] and row['old_ged']:
                delta = float(row['uda_ged']) - float(row['old_ged'])
                if delta:
                    changes['closer' if delta < 0 else 'further'] += 1
                    distances.append([delta, name, *paired.key(row)])
            for tool in ['old', 'uda', 'ida']:
                for metric in ['lines', 'gotos', 'long_lines']:
                    k = f'{tool}_{metric}'
                    changes[k] += int(row[k] or 0)
            for tool, ref in [('old', 'uda'), ('ida', 'ida')]:
                for key in ['hit', 'ged', 'lines', 'status', 'gotos']:
                    assert row[f'{tool}_{key}'] == old[f'{ref}_{key}'], (name, key, row['name'])
    paired.main()
    with (base / 'distances.csv').open('w', newline='') as out:
        writer = csv.writer(out, lineterminator='\n')
        writer.writerow(['delta', 'matrix', 'project', 'name', 'arch', 'compiler', 'opt', 'address'])
        writer.writerows(sorted(distances, reverse=True))
    print(dict(changes))
    print((base/'aggregate.csv').read_text())


if __name__ == '__main__':
    main()
