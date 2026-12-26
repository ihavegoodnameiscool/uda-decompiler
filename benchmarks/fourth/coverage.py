"""Audit paired exports. Count instruction sites only where both builds emitted C."""
import collections
import csv
import json
from pathlib import Path
import re
import sys

root = Path(sys.argv[1])
builds = json.loads((root/'manifest.json').read_text())
with (root/'verified.csv').open() as f:
    scores = {(r['arch'], r['compiler'], r['opt'][1:], r['project'], r['name']): r
              for r in csv.DictReader(f)}
assert len(scores) == sum(len(row['cases']) for row in builds.values())
counts = collections.defaultdict(collections.Counter)
residual = collections.Counter()
changes = []
for build, meta in builds.items():
    arch, compiler, opt, project = build.split('_')
    exports = {}
    for version in ('old', 'uda'):
        path = root/build/'blind'/(version+'.jsonl')
        exports[version] = {r['address']: r.get('code', '') for r in map(json.loads, path.read_text().splitlines())}
        assert sorted(exports[version]) == sorted(meta['cases'].values())
    for name, addr in meta['cases'].items():
        score = scores[arch, compiler, opt, project, name]
        assert int(score['address'], 16) == addr
        if score['old_hit'] != score['uda_hit']:
            changes.append((build, name, score['old_hit'], score['uda_hit'], score['ida_hit']))
        if not all(m[addr] for m in exports.values()):
            continue
        stats = collections.Counter(pairs=1)
        for version, listings in exports.items():
            text = listings[addr].split('// warning:')[0]
            opaque = re.findall(r'\buda_opaque\("([^" ]+)', text)
            stats[version+'_opaque'] += len(opaque)
            stats[version+'_affected'] += int(bool(opaque))
            stats[version+'_args'] += text.count('uda_unknown_args(')
            if version=='uda':
                residual.update(opaque)
        if score['old_hit']=='False' and score['ida_hit']=='True' and stats['old_affected']:
            stats['ida_only_with_asm'] += 1
            stats['now_clear'] += 1-stats['uda_affected']
            stats['now_exact'] += int(score['uda_hit']=='True')
        for key in ('all', arch, project):
            counts[key].update(stats)

fields = 'pairs old_opaque uda_opaque old_affected uda_affected old_args uda_args ida_only_with_asm now_clear now_exact'.split()
print('subset', *fields)
for key in sorted(counts):
    print(key, *(counts[key][f] for f in fields))
print('Remaining opaque instructions', residual.most_common(20))
print('Changes by build and function, previous hit, current hit, IDA hit')
for row in changes:
    print(*row)
