import ida_auto, ida_hexrays, ida_funcs, ida_pro, ida_nalt
import json, traceback
from pathlib import Path
d = Path(ida_nalt.get_input_file_path()).parent
try:
    ida_auto.auto_wait()
    assert ida_hexrays.init_hexrays_plugin()
    (d/'version').write_text(ida_hexrays.get_hexrays_version())
    with (d/'ida.jsonl').open('w') as out:
        for addr in map(int,(d/'addresses').read_text().splitlines()):
            row = dict(address=addr)
            try:
                if d.name == "assist":
                    ida_funcs.add_func(addr)
                    ida_auto.auto_wait()
                func = ida_funcs.get_func(addr)
                if not func or func.start_ea != addr:
                    row['error'] = 'no matching entry'
                else:
                    c = ida_hexrays.decompile(addr)
                    if c:
                        row['code'] = str(c)
                    else:
                        row['error'] = 'no output'
            except Exception as e:
                row['error'] = str(e)
            print(json.dumps(row),file=out,flush=True)
except BaseException:
    (d/'failure').write_text(traceback.format_exc())
    ida_pro.qexit(1)
ida_pro.qexit(0)
