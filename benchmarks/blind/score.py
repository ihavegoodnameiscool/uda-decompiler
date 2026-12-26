from pathlib import Path
import re, json, math, sys
import decbench.metrics
from decbench.models.decompilation import DecompilationResult, DecompilerMetadata, FunctionDecompilation
from decbench.decompilers.raw.common import extract_metrics
from decbench.pipeline.evaluate import evaluate_decompilation
from decbench.utils.cfg import extract_cfgs_from_source

d = Path(sys.argv[1])
tool = sys.argv[2]
cases = json.loads(Path('manifest.json').read_text())[d.name]['cases']
data = {r['address']:r for r in map(json.loads,(d/'blind'/f'{tool}.jsonl').read_text().splitlines())}
assert sorted(data)==sorted(cases.values())
missing = {a for a,r in data.items() if r.get('error')=='no matching entry'}
auto = "--auto" in sys.argv
if missing and not auto:
    extra = {r['address']:r for r in map(json.loads,(d/'assist'/'ida.jsonl').read_text().splitlines())}
    assert extra.keys()==missing
    data.update(extra)
graphs = {}
for src in sorted(d.glob('*.i')):
    graphs.update({k:g for k,g in extract_cfgs_from_source(src).items() if k in cases})
assert graphs.keys()==cases.keys()
funcs, values = {}, {}
for n,a in cases.items():
    row = data[a]
    values[n] = {'assisted':a in missing,'output':bool(row.get('code'))}
    if not row.get('code'):
        values[n]['error'] = row.get('error','missing')
        continue
    code = row['code'].split('// warning: ',1)[0].strip()
    # Match DecBench external ingestion, which remaps only the function's own identifier.
    old = re.search(r'\b(?:sub_0*%x|j_\w+)\b'%a,code.partition('{')[0],re.I).group()
    code = re.sub(r'\b'+re.escape(old)+r'\b',n,code)
    funcs[n] = FunctionDecompilation(name=n,address=a,decompiled_code=code,line_count=code.count('\n')+1,metadata=extract_metrics(code))
    values[n]['lines'] = funcs[n].line_count
item = DecompilationResult(binary_path=(d/'ref').resolve(),binary_name='input',
    decompiler=DecompilerMetadata(decompiler_name=tool+'_external',decompiler_version='frozen',
        failed_functions=sorted(set(cases)-set(funcs)),extra={'slice_scoped':True,'external_submission':True}),functions=funcs)
results = evaluate_decompilation(item,graphs,metrics=['ged','type_match','byte_match'])
for k,res in results.items():
    print(k,len(res.function_results),str(res.errors)[:350],flush=True)
    for n,v in res.function_results.items():
        if math.isfinite(v.value):
            values[n][k] = v.value
        if k=='byte_match':
            values[n]['compiled']=v.metadata.get('compilable',False)
        for key in ['reason','error']:
            if key in v.metadata:
                values[n][k+'_'+key]=str(v.metadata[key])[:200]
    (d/('auto.scores.json' if auto else f'{tool}.scores.json')).write_text(json.dumps(values,indent=2))
