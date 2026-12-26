"""Only compile our own small fixtures. Inspect both listings before execution."""
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path
from elftools.elf.elffile import ELFFile

base = Path(__file__).resolve().parent
src = (base/'fixtures.c').read_text()
names = re.findall(r'^U (\w+)\(', src, re.M)
matrix = {}
for arch, prefix in [('arm64', ''), ('x64', 'x86_64-linux-gnu-')]:
    d = Path(arch+'_gcc_2_fixtures')
    d.mkdir()
    cmd = f'{prefix}gcc -O2 -fno-pie -no-pie -xc - -o /tmp/ref && cat /tmp/ref && {prefix}strip /tmp/ref && cat /tmp/ref >&2'
    p = subprocess.run(['docker','run','--rm','-i','--network','none','--read-only','--tmpfs','/tmp:rw,noexec,nosuid,size=128m','--user','65534:65534','--cap-drop','ALL','uda-matrix:local','sh','-ec',cmd],input=src.encode(),capture_output=True, check=True)
    (d/'ref').write_bytes(p.stdout)
    assert p.stderr.startswith(b'\x7fELF')
    (d/'input').write_bytes(p.stderr)
    with open(d/'ref','rb') as f,open(d/'input','rb') as g:
        elf=ELFFile(f)
        assert elf.get_section_by_name('.text').data()==ELFFile(g).get_section_by_name('.text').data()
        cases={s.name:s['st_value'] for s in elf.get_section_by_name('.symtab').iter_symbols() if s.name in names}
    assert set(cases)==set(names)
    (d/'addresses').write_text('\n'.join(map(str,cases.values())))
    matrix[d.name]=dict(cases=cases,input_sha256=hashlib.sha256(p.stderr).hexdigest())
Path('manifest.json').write_text(json.dumps(matrix,indent=2))
for tool in ['uda','ida']:
    subprocess.run([sys.executable,base.parent/'holdout'/'run.py',tool],check=True)
