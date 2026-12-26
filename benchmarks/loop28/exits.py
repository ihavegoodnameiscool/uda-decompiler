"""Compile a Mach-O fixture, export it and execute the recovered bodies on macOS."""
import subprocess as sp
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

uda = Path(sys.argv[1]).resolve()
fixture = Path(__file__).with_suffix('.c').resolve()
check = r"""
#include <setjmp.h>
static jmp_buf caught;
_Noreturn void stop(void) { longjmp(caught, 1); }
int main(void) {
    unsigned p[3] = {57,0,98};
    for (unsigned i=0; i<65536; ++i) {
        unsigned v = i * 2654435761u;
        _setter(p, v);
        if (_getter(p)!=v || p[1]!=v || p[0]!=57 || p[2]!=98) return 1;
        if (_update(p, ~v)!=~v || p[1]!=~v) return 2;
        unsigned long long pair[2] = {v, ~(unsigned long long)v};
        unsigned long long n = (unsigned long long)i << 32;
        unsigned __int128 r = _pair(pair,n);
        if ((unsigned long long)r != pair[0]-n || (r>>64)!=pair[1]) return 3;
    }
    if (!setjmp(caught)) { _getter(0); return 4; }
    return 0;
}
"""
with TemporaryDirectory() as tmp:
    d = Path(tmp)
    sp.run(['clang','-arch','x86_64','-O2','-fno-inline','-dynamiclib',fixture,
            '-o','exits.dylib'],cwd=d,check=True)
    bodies = [sp.check_output([uda,'exits.dylib','decompile','_'+name,'--c'],
                              cwd=d,text=True) for name in ('setter','getter','update','pair')]
    assert bodies[0].startswith('void _setter(')
    assert 'extern _Noreturn void abort(' in bodies[1]
    assert bodies[3].startswith('unsigned __int128 _pair(')
    # Intercept only the abort call so the failing path can be checked in-process.
    (d/'test.c').write_text('\n'.join(bodies).replace('abort(', 'stop(') + check)
    for opt in ('-O0','-O2'):
        sp.run(['clang',opt,'-std=gnu11','-fsanitize=undefined','-fno-sanitize-recover=all',
                'test.c','-o','test'],cwd=d,check=True)
        sp.run([d/'test'],cwd=d,check=True)
        print(opt, '65536 inputs passed for store, scalar and pair results, plus null exit')
