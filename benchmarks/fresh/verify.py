"""Audit a finished expanded or independent replay and publish per-case data."""
import collections
import csv
import hashlib
import json
import random
import re
import statistics
import sys
from pathlib import Path

base = Path(__file__).resolve().parent
manifest = json.loads(Path('manifest.json').read_text())
known = (base.parent/'holdout'/'manifest.json').read_bytes() == Path('manifest.json').read_bytes()
second = '--second' in sys.argv
if second:
    selections = [base.parent/'eighth', base.parent/'seventh', base.parent/'sixth', base.parent/'fifth', base.parent/'fourth', base.parent/'third', base.parent/'second', base, base.parent/'holdout']
    assert any(Path('manifest.json').read_bytes() == (p/'manifest.json').read_bytes() for p in selections)
elif not known:
    assert Path('manifest.json').read_bytes() == (base/'manifest.json').read_bytes()


def key(row):
    build = '_'.join((row['arch'], row['compiler'], row['opt'][1:], row['project']))
    return build, row['name']


def rows(path):
    with open(path) as f:
        records = list(csv.DictReader(f))
    data = {key(r): r for r in records}
    assert len(data) == len(records)
    return data


data = rows('results.csv')
syntax = {(s['build'], s['function']): s for s in map(json.loads, Path('syntax.jsonl').read_text().splitlines())}
expected = {(b, name): address for b, m in manifest.items() for name, address in m['cases'].items()}
assert expected.keys() == data.keys() == syntax.keys()
if '--latest' in sys.argv:
    assert second
    prior = {'holdout': 'second/expanded', 'fresh': 'second/previous',
             'second': 'second/replay', 'third': 'third/recheck'}
    if '--fp' in sys.argv:
        prior = {'holdout': 'fourth/expanded', 'fresh': 'fourth/previous',
                 'second': 'fourth/second', 'third': 'fourth/third',
                 'fourth': 'fourth/replay', 'fifth': 'fifth/replay'}
    if '--ssa' in sys.argv:
        prior = {'holdout': 'ssa/expanded', 'fresh': 'ssa/previous',
                 'second': 'ssa/second', 'third': 'ssa/third',
                 'fourth': 'ssa/fourth', 'fifth': 'ssa/fifth'}
    if '--control' in sys.argv:
        prior = {k:'control/'+v for k,v in zip(
            ['holdout','fresh','second','third','fourth','fifth'],
            ['expanded','previous','second','third','fourth','fifth'])}
    if '--ir7' in sys.argv:
        prior = {k:'multi/'+v for k,v in zip(
            ['holdout','fresh','second','third','fourth','fifth'],
            ['expanded','previous','second','third','fourth','fifth'])}
        prior['sixth']='sixth/replay'
    if '--cf' in sys.argv:
        prior = {k:'ir7/'+v for k,v in zip(
            ['holdout','fresh','second','third','fourth','fifth','sixth'],
            ['expanded','previous','second','third','fourth','fifth','sixth'])}
    if '--loop28' in sys.argv:
        prior = {k:'cf/'+v for k,v in zip(
            ['holdout','fresh','second','third','fourth','fifth','sixth'],
            ['expanded','previous','second','third','fourth','fifth','sixth'])}
        prior['seventh']='seventh/replay'
    selection, = [p.name for p in selections if Path('manifest.json').read_bytes() == (p/'manifest.json').read_bytes()]
    frozen = rows(base.parent/(prior[selection]+'.csv'))
elif second and (known or Path('manifest.json').read_bytes() == (base/'manifest.json').read_bytes()):
    frozen = rows(base/('expanded-final.csv' if known else 'independent.csv'))
else:
    frozen = rows(base.parent/'holdout'/'flow-results.csv') if known else None
if frozen is not None:
    assert frozen.keys()==data.keys()
    for k, row in data.items():
        for prev, current in [('uda','old'), ('ida','ida')]:
            for metric in ['hit','lines','ged','status']:
                assert frozen[k][prev+'_'+metric].strip()==row[current+'_'+metric].strip(),(k,metric)
for b, m in manifest.items():
    blind = Path(b)/'blind'
    assert hashlib.sha256((blind/'input').read_bytes()).hexdigest() == m['input_sha256']
    for t in ['old', 'uda', 'ida']:
        listing = list(map(json.loads, (blind/(t+'.jsonl')).read_text().splitlines()))
        assert sorted(r['address'] for r in listing) == sorted(m['cases'].values())
        by_address = {r['address']: r.get('code', '').split('// warning: ')[0] for r in listing}
        for name, addr in m['cases'].items():
            r = data[b, name]
            assert int(r['address'], 16) == addr
            code = by_address[addr]
            r[t+'_gotos'] = len(re.findall(r'\bgoto\s+\w+', code)) if code else ''
            r[t+'_long_lines'] = sum(len(l)>120 for l in code.splitlines()) if code else ''
            if t != 'ida':
                r[t+'_syntax'] = syntax[b, name][t]

print('binary', hashlib.sha256(Path('uda').read_bytes()).hexdigest())
print('verified cases', len(data))
for t in ['old', 'uda', 'ida']:
    if t != 'ida':
        print(t, 'syntax OK', sum(r[t+'_syntax']=='ok' for r in data.values()))
    for metric in ['gotos', 'long_lines']:
        print(t, metric, sum(r[t+'_'+metric] or 0 for r in data.values()))
    print(t, 'missing or unparsed', sum(not r[t+'_ged'] for r in data.values()))
    print(t, 'hits', sum(r[t+'_hit']=='True' for r in data.values()))

clusters = collections.defaultdict(list)
wins = collections.Counter()
for r in data.values():
    hit = lambda t: int(r[t+'_hit']=='True')
    clusters[r['project'], r['name']].append(hit('uda')-hit('ida'))
    if hit('uda') and not hit('old'):
        wins[r['project'],r['name']] += 1
print('distinct gains', len(wins), 'largest recurring gain', max(wins.values(), default=0))
pairs = [(sum(v),len(v)) for v in clusters.values()]
rng = random.Random(20261214)
samples = []
for _ in range(10000):
    selected = rng.choices(pairs, k=len(pairs))
    samples.append(100*sum(x for x,_ in selected)/sum(y for _,y in selected))
samples.sort()
print('approximate 95% cluster bootstrap interval in percentage points', round(samples[249],2), round(samples[9749],2))
with open('verified.csv', 'w') as f:
    w = csv.DictWriter(f, fieldnames=list(next(iter(data.values()))), lineterminator='\n')
    w.writeheader()
    for r in data.values():
        w.writerow({k:v.strip() if isinstance(v,str) else v for k,v in r.items()})
