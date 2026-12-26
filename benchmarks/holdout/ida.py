# IDAPython. Input files contain addresses only. No reference types or symbols.
import ida_auto, ida_hexrays, ida_funcs, ida_pro, ida_nalt
import json, traceback
from pathlib import Path
d = Path(ida_nalt.get_input_file_path()).parent
try:
    ida_auto.auto_wait()
    assert ida_hexrays.init_hexrays_plugin()
    addresses=list(map(int,(d/'addresses').read_text().splitlines()))
    def present(a):
        f=ida_funcs.get_func(a)
        return bool(f and f.start_ea==a)
    missing=set(a for a in addresses if not present(a))
    with (d/'ida.jsonl').open('w') as out:
        for a in sorted(addresses,key=lambda a:a in missing):
            row=dict(address=a,assisted=a in missing)
            try:
                if a in missing and not present(a):
                    ida_funcs.add_func(a)
                    ida_auto.auto_wait()
                if present(a):
                    c=ida_hexrays.decompile(a)
                    if c: row['code']=str(c)
                if 'code' not in row: row['error']='no output'
            except Exception as e:
                row['error']=str(e)
            print(json.dumps(row),file=out,flush=True)
except BaseException:
    (d/'failure').write_text(traceback.format_exc())
    ida_pro.qexit(1)
ida_pro.qexit(0)
