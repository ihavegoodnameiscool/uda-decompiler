from pathlib import Path
import subprocess, json, shutil
script = Path(__file__).resolve().with_name('hexrays_run.py')
ida = '/Applications/IDA Professional 9.4.app/Contents/MacOS/idat'
for d in sorted(Path.cwd().glob('*[02]/blind')):
    rows = list(map(json.loads,(d/'ida.jsonl').read_text().splitlines()))
    missed = [str(r['address']) for r in rows if r.get('error')=='no matching entry']
    if missed:
        w=d.parent/'assist'
        w.mkdir()
        shutil.copy(d/'input',w/'input')
        (w/'addresses').write_text('\n'.join(missed))
        subprocess.run([ida,'-A','-L'+str(w/'log'),'-S'+str(script),'-o'+str(w/'analysis.i64'),str(w/'input')],cwd=w,check=True,timeout=300)
