"""Differential check of two consecutive guards with reversed operands on macOS."""
from pathlib import Path
import subprocess as sp
import sys
import tempfile

# ARM64 condition, x86 condition, C operator, signed operands
conditions = [
    ('lt','l','<',True), ('ge','ge','>=',True), ('gt','g','>',True),
    ('le','le','<=',True), ('lo','b','<',False), ('hs','ae','>=',False),
    ('hi','a','>',False), ('ls','be','<=',False), ('eq','e','==',False),
    ('ne','ne','!=',False)
]


def expr(cc, a, b):
    cast = '(int64_t)' if cc[3] else ''
    return f'{cast}{a} {cc[2]} {cast}{b}'


def generate(arch, d, uda):
    arm = arch == 'arm64'
    asm = ['.text']
    cases = {}
    # A conditional return followed by a second comparison in the fallthrough.
    for first in conditions:
        for second in conditions:
            symbol = f'_{arch}_{first[0]}_{second[0]}'
            cases[symbol] = f'{expr(first,"a","b")} ? 3 : ({expr(second,"b","a")} ? 7 : 11)'
            asm += ['.globl '+symbol, symbol+':']
            if arm:
                asm += ['cmp x0,x1','b.'+first[0]+' 1f','cmp x1,x0','b.'+second[0]+' 2f',
                        'mov x0,#11','ret','1: mov x0,#3','ret','2: mov x0,#7','ret']
            else:
                asm += ['cmpq %rsi,%rdi','j'+first[1]+' 1f','cmpq %rdi,%rsi','j'+second[1]+' 2f',
                        'movl $11,%eax','ret','1: movl $3,%eax','ret','2: movl $7,%eax','ret']
    (d/'guards.s').write_text('\n'.join(asm)+'\n')
    sp.run(['clang','-arch',arch,'-dynamiclib','guards.s','-o','guards.dylib'],cwd=d,check=True)
    code = ['#include <stdint.h>', '#include <stdio.h>']
    checks = []
    for name, want in cases.items():
        body = sp.check_output([uda,'guards.dylib','decompile',name,'--c'], cwd=d,text=True)
        code.append(body)
        checks.append(f'if ({name}(a,b) != ({want})) {{ failed++; }}')
    code += ['''int main(void) {
        const uint64_t vals[] = {0,1,2,0x7fffffff,0x80000000,0xffffffff,1ULL<<32,
            INT64_MAX,1ULL<<63,(1ULL<<63)+1,UINT64_MAX-1,UINT64_MAX};
        unsigned failed=0;
        for (unsigned i=0;i<12;i++) for (unsigned j=0;j<12;j++) {
            uint64_t a=vals[i], b=vals[j];''', *checks, '''}
        printf("%u incorrect results out of 14400\\n",failed);
        return failed != 0;
    }''']
    (d/'guards.c').write_text('\n'.join(code))
    success=True
    for opt in ['-O0','-O2']:
        sp.run(['clang',opt,'-std=gnu11','-fsanitize=undefined','-fno-sanitize-recover=all',
                'guards.c','-o','check'],cwd=d,check=True)
        print(arch,opt,len(cases),'guard pairs x 144 inputs',flush=True)
        if sp.run(['./check'],cwd=d).returncode:
            success=False
    return success


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as temp:
        results = [generate(arch,Path(temp),Path(sys.argv[1]).resolve())
                   for arch in ['arm64','x86_64']]
        sys.exit(0 if all(results) else 1)
