import csv, json, statistics
from pathlib import Path
from decbench.utils.cfg import extract_cfgs_from_source

tools = ['uda','ida','auto']
best = dict(ged=0,type_match=1,byte_match=1)
rows = []
for b,m in json.loads(Path('manifest.json').read_text()).items():
    d = Path(b)
    graphs = {}
    for f in d.glob('*.i'):
        graphs.update(extract_cfgs_from_source(f))
    scores = {t:json.loads((d/f'{t}.scores.json').read_text()) for t in tools if t!='auto' or (d/'assist').exists()}
    scores.setdefault('auto',scores['ida'])
    for n,a in m['cases'].items():
        g = graphs[n]
        r = dict(build=b,function=n,address=hex(a),nodes=len(g),branches=sum(k>1 for _,k in g.out_degree()))
        for t in tools:
            v = scores[t][n]
            assert not v['output'] or 'byte_match' in v
            for k in ['output','assisted','lines','compiled','error',*best]:
                r[t+'_'+k]=v.get(k)
            r[t+'_hit']=any(v.get(k)==x for k,x in best.items())
        rows.append(r)
assert len(rows)==360
with open('results.csv','w') as f:
    w = csv.DictWriter(f,fieldnames=rows[0])
    w.writeheader()
    w.writerows(rows)
print('distinct',len({(r['build'][:-1],r['function']) for r in rows}))
for name,subset in [('all',rows),('O0',[r for r in rows if r['build'].endswith('0')]),('O2',[r for r in rows if r['build'].endswith('2')]),*[(b,[r for r in rows if r['build']==b]) for b in sorted({r['build'] for r in rows})],('linear',[r for r in rows if not r['branches']]),('branch',[r for r in rows if r['branches']]),('multi',[r for r in rows if r['branches']>=2]),('both',[r for r in rows if r['uda_output'] and r['ida_output']])]:
    print(name,len(subset),*[sum(r[t+'_hit'] for r in subset) for t in tools], 'GED',*[sum(r[t+'_ged']==0 for r in subset) for t in tools[:2]])
for t in tools:
    print(t,'output,compiled,median lines',*[sum(bool(r[t+'_'+k]) for r in rows) for k in ['output','compiled']],statistics.median(r[t+'_lines'] for r in rows if r[t+'_output']))
    for k,x in best.items():
        vals=[r[t+'_'+k] for r in rows if r[t+'_'+k]!=None]
        print(k,vals.count(x),len(vals),statistics.mean(vals))
for metric in ['hit',*best]:
    pairs = [(r['uda_'+metric],r['ida_'+metric]) for r in rows if None not in (r['uda_'+metric],r['ida_'+metric])]
    print(metric,len(pairs),*[sum(a==best.get(metric,True) for a in col) for col in zip(*pairs)],*[round(statistics.mean(col),4) for col in zip(*pairs)],sum(a>b for a,b in pairs),sum(a<b for a,b in pairs))
# Sensitivity to repeated source functions in different optimization builds.
import random
from collections import Counter
clusters = Counter()
for r in rows:
    clusters[r['build'][:-1],r['function']] += r['uda_hit']-r['ida_hit']
rng = random.Random(20261214)
groups = list(clusters)
sizes = Counter((r['build'][:-1],r['function']) for r in rows)
deltas = []
for _ in range(10000):
    sample = rng.choices(groups,k=len(groups))
    deltas.append(100*sum(clusters[g] for g in sample)/sum(sizes[g] for g in sample))
print('cluster bootstrap, percentage points',*[sorted(deltas)[i] for i in (250,9749)])
for t in tools[:2]:
    print(t,'common metrics only',sum(any(r[t+'_'+k]==v and all(r[u+'_'+k]!=None for u in tools[:2]) for k,v in best.items()) for r in rows))
