from pathlib import Path
import json, hashlib, subprocess, re, collections, tempfile, pickle
from elftools.elf.elffile import ELFFile
from decbench.utils.cfg import extract_cfgs_from_source,strip_system_headers,is_degenerate_source_cfg
import tree_sitter as ts, tree_sitter_cpp
lang=ts.Language(tree_sitter_cpp.language())
parser=ts.Parser(lang)
query=ts.Query(lang,'(function_definition declarator: (function_declarator declarator: (_) @name) body: (compound_statement) @body) @fn')

def cppgraphs(src):
    root=parser.parse(strip_system_headers(src.read_text()).encode()).root_node
    bodies=collections.defaultdict(list)
    for _,v in ts.QueryCursor(query).matches(root):
        fn=v['fn'][0]
        n=v['name'][0].text.decode().split('::')[-1]
        if not re.fullmatch(r'[A-Za-z_]\w*',n): continue
        bodies[n].append(v['body'][0].text.decode() if not fn.has_error and fn.child_by_field_name('type') else None)
    with tempfile.TemporaryDirectory() as tmp:
        p=Path(tmp)/'body.cpp'
        out={}
        def parse(group):
            if not group: return
            p.write_text('\n'.join('int '+n+'() '+b for n,b in group))
            g=extract_cfgs_from_source(p)
            if not g and len(group)>1:
                h=len(group)//2
                parse(group[:h]); parse(group[h:])
            else: out.update(g)
        parse([(n,b[0]) for n,b in bodies.items() if len(b)==1 and b[0]])
        return out

def select(d):
    refs=collections.defaultdict(list)
    cpp=d.name.endswith(('tiny','pugi','jsoncpp','double','box2d','recast'))
    for f in sorted(d.glob('*.i*')):
        graphs=cppgraphs(f) if cpp or d.name.endswith("_jpeg") else extract_cfgs_from_source(f)
        for n,g in graphs.items(): refs[n].append(g)
    with (d/'ref').open('rb') as f,(d/'input').open('rb') as g:
        e=ELFFile(f); s=ELFFile(g)
        assert e.get_section_by_name('.text').data()==s.get_section_by_name('.text').data() and not s.get_section_by_name('.symtab')
        ix=e.get_section_index('.text')
        symbols={x.name:x['st_value'] for x in e.get_section_by_name('.symtab').iter_symbols() if x['st_shndx']==ix and x['st_info']['type']=='STT_FUNC' and x['st_size'] and '.' not in x.name}
    names=list(symbols)
    if cpp:
        names=subprocess.check_output(['docker','exec','-i','uda-fourth' if d.name.endswith('recast') else 'uda-third' if d.name.endswith('box2d') else 'uda-second' if d.name.endswith('double') else 'uda-fresh' if d.name.endswith('jsoncpp') else 'uda-matrix','c++filt'],input='\n'.join(names)+'\n',text=True).splitlines()
        names=[n.split('(')[0].split('::')[-1] for n in names]
    counts=collections.Counter(names)
    ac=collections.Counter(symbols.values())
    eligible={n:a for n,a in zip(names,symbols.values(),strict=True) if counts[n]==ac[a]==len(refs[n])==1 and not is_degenerate_source_cfg(refs[n][0]) and n!='main'}
    chosen=sorted(eligible,key=lambda n:hashlib.sha256((d.name+':'+n).encode()).digest())[:36]
    print(d,len(eligible),len(chosen),flush=True)
    cases={n:eligible[n] for n in chosen}
    (d/'addresses').write_text('\n'.join(map(str,cases.values())))
    (d/'graphs').write_bytes(pickle.dumps({n:refs[n][0] for n in chosen}))
    return dict(input_sha256=hashlib.sha256((d/'input').read_bytes()).hexdigest(),cases=cases,eligible=len(eligible))

matrix={p.parent.name:select(p.parent) for p in sorted(Path().glob('*/input'))}
print(sum(len(m['cases']) for m in matrix.values()))
Path('manifest.json').write_text(json.dumps(matrix,indent=2))
