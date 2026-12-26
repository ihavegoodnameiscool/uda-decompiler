"""Summarize paired exact matches, unavailable listings, and residual gaps."""
import collections
import csv
import sys
from pathlib import Path


def analyze(path):
    with path.open() as f:
        data = list(csv.DictReader(f))
    tools = ('old', 'uda', 'ida')
    def hits(rows, t):
        return sum(r[t + '_hit'] == 'True' for r in rows)

    print(path.name, len(data), 'cases,', len({(r['project'], r['name']) for r in data}), 'project/name groups')
    for key in ['all', 'project', 'branch']:
        for group in sorted({r.get(key, 'all') for r in data}):
            rows = [r for r in data if r.get(key, 'all') == group]
            print(group, len(rows), *(hits(rows, t) for t in tools))

    for t in tools:
        print(t, 'gotos, long lines, unavailable graphs',
              *(sum(int(r[t + '_' + k] or 0) for r in data) for k in ('gotos','long_lines')),
              sum(not r[t + '_ged'] for r in data))
    for t in ['old', 'uda']:
        bad = collections.Counter(r[t + '_syntax'] for r in data if r[t + '_syntax'] != 'ok')
        print(t, 'syntax failures', sum(bad.values()), bad.most_common(5))
    for t in ['old', 'ida']:
        wins = [r for r in data if r['uda_hit'] == 'True' and r[t+'_hit'] != 'True']
        losses = [r for r in data if r['uda_hit'] != 'True' and r[t+'_hit'] == 'True']
        print('against', t, 'wins, losses', len(wins), len(losses))
        for group, rows in [('wins', wins), ('losses', losses)]:
            names = collections.Counter((r['project'], r['name']) for r in rows)
            print(group,'distinct names',len(names),'largest groups',names.most_common(4))
        print('losses with >=2 branches', sum(r['branch']=='2' for r in losses),
              'losses with no UDA goto', sum(r['uda_gotos']=='0' for r in losses))
        shared = [r for r in data if r['uda_ged'] and r[t+'_ged']]
        print('shared graph count, UDA closer, other closer',len(shared),
              sum(float(r['uda_ged']) < float(r[t+'_ged']) for r in shared),
              sum(float(r['uda_ged']) > float(r[t+'_ged']) for r in shared))


if __name__ == '__main__':
    for arg in sys.argv[1:]:
        analyze(Path(arg))
