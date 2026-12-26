"""Check paired CSVs and summarize the change without requiring the toolchain."""
import csv
from collections import Counter
from pathlib import Path

base = Path(__file__).resolve().parent


def load(name):
    with (base / (name + '.csv')).open() as f:
        rows = list(csv.DictReader(f))
    data = {(r['project'], r['name'], r['arch'], r['compiler'], r['opt']): r for r in rows}
    assert len(rows) == len(data)
    return data


def exact(r, tool):
    return int(r[tool + '_hit'] == 'True')


def report(name):
    data = load(name)
    sample = list(data.values())
    print(name, len(data), 'cases', len({k[:2] for k in data}), 'project/name groups')
    tools = ['old', 'uda', 'ida']
    for key in ['all', 'project', 'branch', 'arch', 'opt']:
        for group in sorted({r.get(key,'all') for r in sample}):
            rows = [r for r in sample if r.get(key, 'all') == group]
            print(group, len(rows), *(sum(exact(r,t) for r in rows) for t in tools))
    for t in ['old','ida']:
        delta = {k:exact(r,'uda')-exact(r,t) for k,r in data.items()}
        print('against',t,'wins/ties/losses', *(list(delta.values()).count(i) for i in [1,0,-1]))
        print('groups with gains / losses', *(len({k[:2] for k,d in delta.items() if d==i}) for i in [1,-1]))
    for t in ['old', 'uda']:
        print(t, 'syntax failures', Counter(r[t+'_syntax'] for r in sample if r[t+'_syntax']!='ok').most_common(5))
    if name == 'replay':
        first = load('blind')
        assert first.keys() == data.keys()
        for k,r in data.items():
            assert all(first[k][f]==v for f,v in r.items() if not f.startswith('uda_'))
        print('changed rows after corrections', sum(first[k]!=r for k,r in data.items()))
        print('changed exact outcomes', sum(first[k]['uda_hit']!=r['uda_hit'] for k,r in data.items()))


if __name__ == '__main__':
    for name in ['expanded','previous','replay']:
        report(name)
