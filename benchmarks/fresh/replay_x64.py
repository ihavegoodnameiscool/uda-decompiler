"""Post-holdout x86 regression check. Reuse only the untouched ARM64 subset."""
import hashlib
import json
import shutil
import subprocess
import sys
from pathlib import Path

base = Path(__file__).resolve().parent
scripts = base.parent/'holdout'
previous = Path(sys.argv[1]).resolve()
assert not any(Path().iterdir())
assert (previous/'uda').is_file()
manifest = (previous/'manifest.json').read_bytes()
assert manifest in [(p/'manifest.json').read_bytes() for p in (base,scripts)]
Path('manifest.json').write_bytes(manifest)
shutil.copy('../release/uda','uda')
print(hashlib.sha256(Path('uda').read_bytes()).hexdigest(),flush=True)
matrix = json.loads(manifest)
for b in matrix:
    d=Path(b)
    (d/'blind').mkdir(parents=True)
    files=['addresses','graphs','input','blind/old.jsonl','blind/ida.jsonl','ida.scored.json','old.scored.json']
    if b.startswith('arm64_'):
        files+=['blind/uda.jsonl','uda.scored.json']
    for f in files:
        assert (previous/b/f).is_file()
        (d/f).symlink_to((previous/b/f).resolve())
subprocess.run([sys.executable,scripts/'run.py','uda'],check=True)
for b in matrix:
    d=Path(b)
    if b.startswith('x64_') and (d/'blind/uda.jsonl').read_bytes()==(previous/d/'blind/uda.jsonl').read_bytes():
        (d/'uda.scored.json').symlink_to(previous/d/'uda.scored.json')
subprocess.run([sys.executable,scripts/'score_matrix.py'], check=True)
orig = {(r['build'], r['function']):r for r in map(json.loads,(previous/'syntax.jsonl').read_text().splitlines())}
with open('syntax.jsonl','w') as out:
    for b,m in matrix.items():
        def records(root):
            return {r['address']:r.get('code') for r in map(json.loads,(root/b/'blind/uda.jsonl').read_text().splitlines())}
        old,new = records(previous),records(Path())
        for n,a in m['cases'].items():
            row=orig[b,n].copy()
            if old[a]!=new[a]:
                if not new[a]:
                    row['uda']='missing'
                else:
                    p=subprocess.run(['clang','-xc','-std=gnu11','-Wno-everything','-fsyntax-only','-'],input=new[a],text=True,capture_output=True,timeout=45)
                    row['uda']='ok' if not p.returncode else 'compiler failure'
            print(json.dumps(row),file=out)
subprocess.run([sys.executable,base/'verify.py'], check=True)
