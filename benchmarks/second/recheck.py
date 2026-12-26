"""Re-export all cases. Reuse graph scores only for byte-identical builds."""
from pathlib import Path
import hashlib
import json
import shutil
import subprocess
import sys

here = Path(__file__).resolve().parent
scripts = here.parent / 'holdout'
previous = Path(sys.argv[2]).resolve()
# --latest promotes a historical candidate to baseline. --refresh
# keeps that baseline fixed across subsequent iterations.
latest = '--latest' in sys.argv and '--refresh' not in sys.argv

def reference(path):
    name = str(path).replace('old.', 'uda.') if latest else path
    return previous/name


assert not list(Path().iterdir())
shutil.copy(previous / 'manifest.json', 'manifest.json')
shutil.copy(sys.argv[1], 'uda')
print('binary', hashlib.sha256(Path('uda').read_bytes()).hexdigest(), flush=True)
builds = json.loads(Path('manifest.json').read_text())
for name in builds:
    d = Path(name)
    (d/'blind').mkdir(parents=True)
    for path in ['input', 'addresses', 'graphs', 'blind/old.jsonl', 'blind/ida.jsonl']:
        (d/path).symlink_to(reference(d/path).resolve(strict=True))

subprocess.run([sys.executable, scripts/'run.py', 'uda'], check=True)
changed = 0
for name in builds:
    d = Path(name)
    for tool in ['old', 'ida', 'uda']:
        listing = d/'blind'/f'{tool}.jsonl'
        cache = d/f'{tool}.scored.json'
        if listing.read_bytes() == reference(listing).read_bytes():
            cache.symlink_to(reference(cache).resolve(strict=True))
        else:
            assert tool == 'uda'
            before = {r['address']:r for r in map(json.loads, reference(listing).read_text().splitlines())}
            changed += sum(r != before[r['address']] for r in map(json.loads, listing.read_text().splitlines()))
print('changed listings', changed, flush=True)
with open('syntax.log','w') as f:
    check = subprocess.Popen([sys.executable, scripts/'check_exports.py'], stdout=f)
    subprocess.run([sys.executable, scripts/'score_matrix.py'], check=True)
    assert check.wait() == 0
subprocess.run([sys.executable, here.parent/'fresh/verify.py', '--second', *sys.argv[3:]], check=True)
