"""Repeat a previous matrix or run a new one after locking selection."""
from pathlib import Path
import hashlib
import json
import shutil
import subprocess
import sys

here = Path(__file__).resolve().parent
scripts = here.parent / 'holdout'
python = sys.executable
candidate = Path(sys.argv[1])
if len(sys.argv) == 3:
    # These are local, previously generated graph and decompiler artifacts.
    previous = Path(sys.argv[2]).resolve()
    assert not list(Path().iterdir())
    shutil.copy(previous / 'manifest.json', 'manifest.json')
    for name in json.loads(Path('manifest.json').read_text()):
        d = Path(name)
        (d / 'blind').mkdir(parents=True)
        for path in ('graphs', 'addresses', 'input', 'blind/ida.jsonl', 'ida.scored.json',
                     'blind/uda.jsonl', 'uda.scored.json'):
            original = previous / name / path
            assert original.exists()
            (d / path.replace('uda.', 'old.')).symlink_to(original.resolve())
else:
    assert Path('manifest.json').read_bytes() in [(here.parent/p/'manifest.json').read_bytes() for p in ['second','third','fourth','fifth'] if (here.parent/p/'manifest.json').exists()]
    for d in json.loads(Path('manifest.json').read_text()):
        assert not (Path(d)/'blind/uda.jsonl').exists()
        assert not (Path(d)/'uda.scored.json').exists()
shutil.copy(candidate, 'uda')
print('binary', hashlib.sha256(Path('uda').read_bytes()).hexdigest(), flush=True)
subprocess.run([python, scripts/'run.py','uda'],check=True)
with open('syntax.log','w') as f:
    check = subprocess.Popen([python,scripts/'check_exports.py'],stdout=f)
    subprocess.run([python,scripts/'score_matrix.py'],check=True)
    assert check.wait()==0
subprocess.run([python,here.parent/'fresh/verify.py','--second'],check=True)
