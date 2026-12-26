"""After manually inspecting our own fixture listings, compare with source."""
import json
import re
import subprocess
import tempfile
from pathlib import Path

base = Path(__file__).resolve().parent
src = (base/'fixtures.c').read_text().split('int main(')[0]
header = '#include <stdbool.h>\n#define __fastcall\n#define __int64 long long\n'
cases = json.loads(Path('manifest.json').read_text())
assert {k for k in cases} == {'arm64_gcc_2_fixtures','x64_gcc_2_fixtures'}
for tool in ['ida','uda']:
    passed = 0
    for b, m in cases.items():
        rows = {r['address']: r for r in map(json.loads, (Path(b)/'blind'/(tool+'.jsonl')).read_text().splitlines())}
        for name, addr in m['cases'].items():
            code = rows[addr].get('code','')
            entry = re.search(r'\bsub_[0-9a-fA-F]+\(',code)
            if not entry or 'unknown_condition' in code:
                print(tool,b,name,'unresolved')
                continue
            body = header + src + code + '\nint main(void){for(U x=0;x<65536;x++) if((U)' + entry.group(0) + 'x)!=' + name + '(x))return 1;return 0;}'
            with tempfile.TemporaryDirectory() as d:
                path=Path(d)/'test.c'
                path.write_text(body)
                exe=path.with_suffix('')
                for opt in ['-O0','-O2']:
                    p=subprocess.run(['clang',opt,'-fwrapv',path,'-o',exe],capture_output=True)
                    if p.returncode or subprocess.run([exe],timeout=5).returncode:
                        print(tool,b,name,'failed',opt)
                        break
                else:
                    passed+=1
    print(tool,passed,'of 16')
