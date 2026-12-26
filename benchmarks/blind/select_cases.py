from collections import Counter
from pathlib import Path
import json, hashlib, re
from elftools.elf.elffile import ELFFile
from decbench.utils.cfg import extract_cfgs_from_source

def sha(data):
    return hashlib.sha256(data).hexdigest()

manifest = {}
for d in sorted(Path().glob('*[02]')):
    graphs = Counter()
    for src in sorted(d.glob('*.i')):
        graphs.update(extract_cfgs_from_source(src).keys())
    with (d/'ref').open('rb') as f, (d/'input').open('rb') as g:
        elf, stripped = ELFFile(f), ELFFile(g)
        assert elf.get_section_by_name('.text').data() == stripped.get_section_by_name('.text').data()
        assert not stripped.get_section_by_name('.symtab')
        syms = [s for s in elf.get_section_by_name('.symtab').iter_symbols()
                if s['st_info']['type']=='STT_FUNC' and s['st_shndx']==elf.get_section_index('.text') and s['st_size']]
        names = Counter(s.name for s in syms)
        eligible = {s.name:s['st_value'] for s in syms if names[s.name]==graphs[s.name]==1
                    and re.fullmatch(r'[a-zA-Z_]\w*',s.name) and s.name!='main'}
    chosen = sorted(eligible,key=lambda n:sha((d.name[:-1]+':'+n).encode()))[:60]
    print(d,len(graphs),len(eligible),len(chosen))
    assert chosen
    cases = {n:eligible[n] for n in chosen}
    manifest[d.name] = dict(input_sha256=sha((d/'input').read_bytes()),eligible=len(eligible),cases=cases)
    (d/'addresses').write_text('\n'.join(map(str,cases.values())))
Path('manifest.json').write_text(json.dumps(manifest,indent=2))
