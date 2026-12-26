"""Paired deltas and a separate sensitivity check for register annotations."""
import collections,csv,json,re,pickle,tempfile
from pathlib import Path
from decbench.metrics.ged import GEDMetric
from decbench.models.decompilation import FunctionDecompilation
from decbench.utils.cfg import extract_cfgs_from_source
rows=list(csv.DictReader(open('results.csv')))
assert len(rows)==2808 and len({(r['arch'],r['compiler'],r['opt'],r['project'],r['name']) for r in rows})==2808
for t in ['old','uda','ida']:
    print(t,collections.Counter(r[t+'_status'].strip()[:60] for r in rows))
for k in ['lines','ged']:
    for t in ['old','ida']:
        pairs=[(float(r['uda_'+k]),float(r[t+'_'+k])) for r in rows if r['uda_'+k] and r[t+'_'+k]]
        print('uda',k,'vs',t,'smaller equal larger',sum(a<b for a,b in pairs),sum(a==b for a,b in pairs),sum(a>b for a,b in pairs))
for arch in ['arm64','x64']:
    subset=[r for r in rows if r['arch']==arch]
    print(arch,'exports',*[sum(bool(r[t+'_lines']) for r in subset) for t in ['uda','ida']])
print('ida hits without requested starts',sum(r['ida_hit']=='True' and r['assisted']=='False' for r in rows))
matched=extra=0
with tempfile.TemporaryDirectory() as tmp:
    p=Path(tmp)/'candidate.c'
    for r in rows:
        if r['ida_status']!='parse': continue
        d=Path('_'.join([r['arch'],r['compiler'],r['opt'][1:],r['project']]))
        addr=int(r['address'],16)
        code=next(x['code'] for x in map(json.loads,(d/'blind/ida.jsonl').read_text().splitlines()) if x['address']==addr)
        head,brace,body=code.partition('{')
        h=re.sub(r'@<[^>]+>|\b__user(?:call|purge)\b','',head)
        if h==head:continue
        p.write_text(h+brace+body)
        graphs=extract_cfgs_from_source(p,sanitize_decompiled=True)
        names=[n for n in graphs if re.search(r'\b'+re.escape(n)+r'\s*\(',h)]
        if len(names)!=1:continue
        n=names[0]
        g=pickle.loads((d/'graphs').read_bytes())[r['name']]
        matched+=1
        extra+=int(GEDMetric().compute_for_function(FunctionDecompilation(name=n,address=addr,decompiled_code=code,line_count=len(code.splitlines())),source_cfg=g,decompiled_cfg=graphs[n]).value==0)
print('separate IDA signature normalization, extra parsed and extra hits',matched,extra)
