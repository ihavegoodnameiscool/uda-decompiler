"""Count changes in raw exports, before any graph parsing or scoring."""
from collections import Counter
from pathlib import Path
import csv
import json
import re
import sys

# Operate on local replay outputs. No disassembler or runtime is needed.
base = Path(__file__).resolve().parent
patterns = {
    'unconditional_loops': r'^\s*while \((?:1|true)\) \{',
    'conditional_loops': r'^\s*while \((?!(?:1|true)\) \{)',
    'switches': r'^\s*switch \(',
    'flag_placeholders': r'\bflags\("',
    'assertion_calls': r'\b__assert_fail\("',
    'gotos': r'\bgoto \w+;',
}


def listings(path):
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    by_address = {r['address']: r.get('code', '').split('// warning:')[0] for r in rows}
    assert len(rows) == len(by_address)
    return by_address


def inspect(root):
    runs = json.loads((root/'manifest.json').read_text())
    totals = Counter()
    for build, manifest in runs.items():
        folder = root/build/'blind'
        old = listings(folder/'old.jsonl')
        new = listings(folder/'uda.jsonl')
        assert old.keys() == new.keys() == set(manifest['cases'].values())
        totals['cases'] += len(old)
        for address, before in old.items():
            after = new[address]
            totals['changed'] += before != after
            for key, pattern in patterns.items():
                for label, text in [('old', before), ('uda', after)]:
                    totals[f'{label}_{key}'] += len(re.findall(pattern, text, re.MULTILINE))
    return totals


def main(expected=6):
    rows = {Path(arg).name: inspect(Path(arg)) for arg in sys.argv[1:]}
    assert len(rows) == expected
    total = Counter()
    for counts in rows.values():
        total.update(counts)
    rows['all'] = total
    with (base/'listings.csv').open('w', newline='') as out:
        writer = csv.DictWriter(out, fieldnames=['matrix', *total], lineterminator='\n')
        writer.writeheader()
        for name, values in rows.items():
            writer.writerow({'matrix': name, **values})
    print(total)


if __name__ == '__main__':
    main()
