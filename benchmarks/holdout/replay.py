"""Run in a fresh directory under target. Reuse only frozen inputs and scores."""
import json, pathlib, shutil, hashlib, subprocess, sys
p=pathlib.Path
base=p('../flow-ready' if '--flow' in sys.argv else '../holdout')
here=p(__file__).resolve().parent
if any(p().iterdir()):
    # A redirected log may already exist, but any previous inputs or
    # cached scores would invalidate a replay.
    if any(a.name!='log' for a in p().iterdir()):
        raise RuntimeError('Use an empty artifact directory')
assert (base/'manifest.json').read_bytes()==(here/'manifest.json').read_bytes()
shutil.copy(base/'manifest.json','manifest.json')
for name in json.loads(p('manifest.json').read_text()):
    d=p(name)
    d.mkdir(exist_ok=True)
    for f in ('input','graphs','addresses','ida.scored.json','blind/ida.jsonl','blind/uda.jsonl','uda.scored.json'):
        out=d/f.replace('uda.','old.')
        out.parent.mkdir(exist_ok=True)
        if not out.exists():out.symlink_to((base/name/f).resolve())
shutil.copy('../release/uda','uda')
print(hashlib.sha256(p('uda').read_bytes()).hexdigest(),flush=True)
subprocess.run([sys.executable,here/'run.py','uda'],check=True)
subprocess.run([sys.executable,here/'score_matrix.py'],check=True)
