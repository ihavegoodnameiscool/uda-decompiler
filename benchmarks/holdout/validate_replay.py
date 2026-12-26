"""Validate all keys and frozen scores before publishing a local comparison."""
import csv,json,collections,statistics
from pathlib import Path
base=Path(__file__).resolve().parent
def key(r):return ('_'.join([r['arch'],r['compiler'],r['opt'][1:],r['project']]),r['name'])
def load(p):
    rows=list(csv.DictReader(open(p)))
    data={key(r):r for r in rows}
    assert len(data)==len(rows)==2808
    return data
old=load(base/'results.csv')
new=load('results.csv')
syntax={(s['build'],s['function']):s for s in map(json.loads,open('syntax.jsonl'))}
assert old.keys()==new.keys()==syntax.keys()
for k,r in new.items():
    assert r['address']==old[k]['address']
    for src,dst in [('uda','old'),('ida','ida')]:
        for m in ['lines','hit','ged','status']:
            assert old[k][src+'_'+m].strip()==r[dst+'_'+m].strip(),(k,m)
print('syntax',collections.Counter((s['old']=='ok',s['uda']=='ok') for s in syntax.values()))
for label,items in [('all',new),('previously missing',[k for k in new if not new[k]['old_lines']]),('ARM64 missing',[k for k in new if not new[k]['old_lines'] and new[k]['arch']=='arm64']),('multiple branches',[k for k in new if new[k]['branch']=='2'])]:
    print(label,len(items),'previous / new / IDA',*[sum(new[k][t+'_hit']=='True' for k in items) for t in ['old','uda','ida']],'syntax OK',sum(syntax[k]['uda']=='ok' for k in items))
    print('gains / losses',*[sum(new[k]['old_hit']==v and new[k]['uda_hit']!=v for k in items) for v in ['False','True']])
print('unique improved project/name pairs',len({(new[k]['project'],k[1]) for k in new if new[k]['old_hit']=='False' and new[k]['uda_hit']=='True'}))
with open('comparison.csv','w') as f:
    w=csv.writer(f,lineterminator='\n')
    w.writerow([*next(iter(new.values())).keys(),'old_syntax','uda_syntax'])
    for k,r in new.items():
        w.writerow([*(v.strip() for v in r.values()),syntax[k]['old'],syntax[k]['uda']])
