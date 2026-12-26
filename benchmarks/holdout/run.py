import json, subprocess, hashlib, shutil, sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
root=Path.cwd()
ida='/Applications/IDA Professional 9.4.app/Contents/MacOS/idat'
script=Path(__file__).resolve().with_name('ida.py')
tool=sys.argv[1]
binary={'old':root/'baseline' if '--baseline' in sys.argv else root.parent/('flow-ready' if '--flow' in sys.argv else 'blind-v1')/'uda','uda':root/'uda'}
def run(a):
    row={'address':a}
    try:
        p=subprocess.run([binary[tool],'input','decompile',hex(a),'--c'],cwd=d,capture_output=True,text=True,timeout=45)
        if p.returncode or not p.stdout.strip(): row['error']=p.stderr[:250]
        else: row['code']=p.stdout
    except subprocess.TimeoutExpired:
        row['error']='timeout'
    return row

with ThreadPoolExecutor(4) as pool:
    for b,m in json.loads(Path('manifest.json').read_text()).items():
        d=root/b/'blind'
        d.mkdir(exist_ok=True)
        for f in ('addresses','input'):
            if not (d/f).exists(): shutil.copy(d.parent/f,d/f)
        assert hashlib.sha256((d/'input').read_bytes()).hexdigest()==m['input_sha256']
        addresses=list(m['cases'].values())
        dest=d/(tool+'.jsonl')
        if dest.exists() and len(dest.read_text().splitlines())==len(addresses): continue
        if tool=='ida':
            subprocess.run([ida,'-A','-L'+str(d/'log'),'-S'+str(script),'-o'+str(d/'analysis.i64'),str(d/'input')],cwd=d,timeout=300,check=True)
        else:
            with dest.open('w') as out:
                for r in pool.map(run,addresses):
                    print(json.dumps(r),file=out,flush=True)
        assert set(json.loads(l)['address'] for l in dest.read_text().splitlines())==set(addresses)
        print(b,flush=True)
