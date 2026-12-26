"""Run clang syntax checks on generated text, without linking or executing."""
from pathlib import Path
import json,subprocess,concurrent.futures,sys,collections
def check(job):
    b,t,r=job
    if 'code' not in r:return (b,t,r['address'],'missing')
    p=subprocess.run(['clang','-xc','-std=gnu11','-Wno-everything','-fsyntax-only','-'],input=r['code'],text=True,capture_output=True,timeout=45)
    if p.returncode:
        return b,t,r['address'],next((v.split('error: ')[-1] for v in p.stderr.splitlines() if 'error:' in v),'compiler failure')
    return b,t,r['address'],'ok'
with concurrent.futures.ThreadPoolExecutor(3) as pool,open('syntax.jsonl','w') as out:
    counts=collections.Counter()
    for b,m in json.loads(Path('manifest.json').read_text()).items():
        d=Path(b)/'blind'
        jobs={t:{r['address']:r for r in map(json.loads,(d/f'{t}.jsonl').read_text().splitlines())} for t in ['uda','old']}
        assert set(m['cases'].values())==jobs['uda'].keys()==jobs['old'].keys()
        def pending():
            for a,r in jobs['uda'].items():
                yield b,'uda',r
                if jobs['old'][a].get('code')!=r.get('code'):
                    yield b,'old',jobs['old'][a]
        results={(t,a):v for _,t,a,v in pool.map(check,pending())}
        for n,a in m['cases'].items():
            v=results['uda',a]
            old=results.get(('old',a),v)
            counts[old=='ok',v=='ok']+=1
            print(json.dumps(dict(build=b,function=n,old=old,uda=v)),file=out,flush=True)
    print(counts)
