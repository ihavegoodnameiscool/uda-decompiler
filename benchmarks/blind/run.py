from pathlib import Path
import subprocess, json, shutil, concurrent.futures, hashlib
root = Path.cwd()
script = Path(__file__).resolve().with_name('hexrays_run.py')
ida = '/Applications/IDA Professional 9.4.app/Contents/MacOS/idat'
def uda(job):
    d, addr = job
    row = dict(address=addr)
    try:
        p = subprocess.run([root/'uda','input','decompile',hex(addr),'--c'], cwd=d, capture_output=True, text=True, timeout=45)
        if p.returncode or not p.stdout.strip():
            row['error'] = p.stderr[:300]
        else:
            row['code'] = p.stdout
    except subprocess.TimeoutExpired:
        row['error'] = 'timeout'
    return row

def hexrays(d):
    subprocess.run([ida,'-A','-L'+str(d/'log'),'-S'+str(script),'-o'+str(d/'analysis.i64'),str(d/'input')],cwd=d,check=True,timeout=300)
    assert (d/'ida.jsonl').exists()
with concurrent.futures.ThreadPoolExecutor(6) as pool, concurrent.futures.ThreadPoolExecutor(1) as idapool:
    runs = []
    for b, m in json.loads(Path('manifest.json').read_text()).items():
        d = root/b/'blind'
        d.mkdir()
        for f in ('input','addresses'):
            shutil.copy(d.parent/f,d/f)
        assert hashlib.sha256((d/'input').read_bytes()).hexdigest()==m['input_sha256']
        runs.append(idapool.submit(hexrays,d))
        with (d/'uda.jsonl').open('w') as out:
            for row in pool.map(uda,[(d,a) for a in m['cases'].values()]):
                print(json.dumps(row),file=out,flush=True)
    for r in runs:
        r.result()
