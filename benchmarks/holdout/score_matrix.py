"""Score independently so one syntax failure cannot invalidate neighbors."""
import json,math,pickle,sys,csv,statistics,tempfile,re,logging
from pathlib import Path
from decbench.utils.cfg import extract_cfgs_from_source
from decbench.metrics.ged import GEDMetric
from decbench.models.decompilation import FunctionDecompilation
logging.disable(logging.WARNING)
tools=['old','uda','ida']
metric=GEDMetric()

def score(r,ref):
    if not r.get('code'): return dict(status=r.get('error','missing').strip()[:100],hit=False)
    code=r['code'].split('// warning: ',1)[0].strip()
    row=dict(status='parse',lines=len(code.splitlines()),hit=False)
    tmp.write_text(code)
    graphs=extract_cfgs_from_source(tmp,sanitize_decompiled=True)
    # Joern includes extern declarations in the map. Only use the
    # graph for the emitted definition (including named thunks).
    header=code.partition('{')[0]
    names=[n for n in graphs if re.search(r'\b'+re.escape(n)+r'\s*\(',header)]
    if len(names)!=1: return row
    name=names[0]
    g=graphs[name]
    func=FunctionDecompilation(name=name,address=r['address'],decompiled_code=code,line_count=row['lines'])
    value=metric.compute_for_function(func,source_cfg=ref,decompiled_cfg=g).value
    if math.isfinite(value):
        row.update(status='ok',ged=value,hit=value==0)
    return row

def report(rows):
    print('unique project / names',len(set((r['project'],r['name']) for r in rows)))
    for key in ['all','arch','compiler','opt','project','branch','lang']:
        groups=['all'] if key=='all' else sorted(set(r[key] for r in rows))
        for label in groups:
            g=[r for r in rows if key=='all' or r[key]==label]
            print(label,len(g),*[sum(r[t+'_hit'] for r in g) for t in tools])
    for t in tools:
        print(t,'output parsed median',sum(r[t+'_lines']!=None for r in rows),sum(r[t+'_ged']!=None for r in rows),statistics.median(r[t+'_lines'] for r in rows if r[t+'_lines']))
    for t in ['old','ida']:
        both=[r for r in rows if None not in [r['uda_ged'],r[t+'_ged']]]
        print('uda vs',t,'common',len(both),'hits',sum(r['uda_hit'] for r in both),sum(r[t+'_hit'] for r in both),'lower ged',sum(r['uda_ged']<r[t+'_ged'] for r in both),sum(r['uda_ged']>r[t+'_ged'] for r in both))
        print('uda only',sum(r['uda_hit'] and not r[t+'_hit'] for r in rows),t,'only',sum(r[t+'_hit'] and not r['uda_hit'] for r in rows))
    print('ida requested starts',sum(r['assisted'] for r in rows))
    print('timeouts',*[sum(r[t+'_status']=='timeout' for r in rows) for t in tools])

manifest=json.loads(Path('manifest.json').read_text())
rows=[]
with tempfile.TemporaryDirectory() as tmpdir:
    tmp=Path(tmpdir)/'candidate.c'
    for b,m in manifest.items():
        d=Path(b)
        graphs=pickle.loads((d/'graphs').read_bytes())
        allscores={}
        for t in tools:
            dest=d/(t+'.scored.json')
            src=d/'blind'/(t+'.jsonl')
            if not src.exists() or len(src.read_text().splitlines())!=len(m['cases']): continue
            data={r['address']:r for r in map(json.loads,src.read_text().splitlines())}
            assert sorted(data)==sorted(m['cases'].values())
            if not dest.exists():
                scores={n:dict(score(data[a],graphs[n]),assisted=data[a].get('assisted',False)) for n,a in m['cases'].items()}
                dest.write_text(json.dumps(scores))
            allscores[t]=json.loads(dest.read_text())
        if len(allscores)<3: continue
        for n,a in m['cases'].items():
            arch,cc,opt,p=b.split('_')
            row=dict(arch=arch,compiler=cc,opt='O'+opt,project=p,lang='cpp' if p in ['tiny','pugi','jsoncpp','double','box2d','recast'] else 'c',name=n,address=hex(a),branch=min(2,sum(k>1 for _,k in graphs[n].out_degree())),assisted=allscores['ida'][n]['assisted'])
            for t in tools:
                for k in ['hit','ged','lines','status']:row[t+'_'+k]=allscores[t][n].get(k)
            rows.append(row)
if rows:
    report(rows)
    if len(rows)==sum(len(m['cases']) for m in manifest.values()):
        with open('results.csv','w') as f:
            w=csv.DictWriter(f,fieldnames=rows[0]); w.writeheader(); w.writerows(rows)
