"""Self-contained scalar SSA and control-flow tests. Execute only our generated functions."""
from pathlib import Path
import subprocess as sp
import sys

uda = Path(sys.argv[1]).resolve()
arm = {
    'diamond': 'fcmp s0,s1; b.mi 1f; fsub s2,s0,s1; b 2f; 1: fadd s2,s0,s1; 2: fmul s0,s2,s2',
    'edge': 'fcmp s0,s1; b.ge 1f; fneg s0,s1; 1: fadd s0,s0,s1',
    'snapshot': 'fcmp s0,s1; fneg s0,s0; fcsel s0,s0,s1,mi',
    'loop': 'fmov s2,#1.0; 1: fadd s0,s0,s2; fsub s1,s1,s2; fcmp s1,#0.0; b.gt 1b',
    'nested': 'fmov s2,#1.0; 1: fcmp s0,#0.0; b.mi 2f; fsub s0,s0,s2; b 3f; 2: fadd s0,s0,s2; 3: fsub s1,s1,s2; fcmp s1,#0.0; b.gt 1b',
    'chain': 'fmul s2,s0,s1; fsub s3,s0,s1; fdiv s0,s2,s3',
    'reuse': 'fsub s2,s0,s1; fmul s0,s2,s2',
}
x64 = {
    'diamond': 'ucomiss %xmm0,%xmm1; ja 1f; subss %xmm1,%xmm0; jmp 2f; 1: addss %xmm1,%xmm0; 2: mulss %xmm0,%xmm0',
    'edge': 'ucomiss %xmm1,%xmm0; jae 1f; movss %xmm1,%xmm0; 1: addss %xmm1,%xmm0',
    'chain': 'movss %xmm0,%xmm2; mulss %xmm1,%xmm2; subss %xmm1,%xmm0; divss %xmm0,%xmm2; movss %xmm2,%xmm0',
}
# Choose constants so that unordered cannot pass simply by returning NaN.
for cc in 'eq ne mi pl vs vc hi ls ge lt gt le lo hs'.split():
    arm['cc_'+cc] = f'fcmp s0,s1; fmov s2,#1.0; fmov s3,#-1.0; fcsel s0,s2,s3,{cc}'
for cc in 'e ne a ae b be p np'.split():
    x64['cc_'+cc] = f'ucomiss %xmm1,%xmm0; j{cc} 1f; movss %xmm3,%xmm0; jmp 2f; 1: movss %xmm2,%xmm0; 2: movss %xmm0,%xmm0'
exports = []
for arch, prefix, cases in [('arm64', 'arm', arm), ('x86_64', 'x64', x64)]:
    src = Path(arch + '.s')
    img = arch + '.dylib'
    assembly = ['.text']
    for name, ins in cases.items():
        symbol = f'_{prefix}_{name}'
        assembly.extend([f'.globl {symbol}', symbol + ':', *ins.split('; '), 'ret'])
    src.write_text('\n'.join(assembly) + '\n')
    sp.run(['clang', '-arch', arch, '-dynamiclib', '-Wl,-no_uuid', src, '-o', img],
           check=True)
    for name in cases:
        symbol = f'_{prefix}_{name}'
        text = sp.check_output([uda, img, 'decompile', symbol, '--c'], text=True)
        assert symbol + '(' in text and 'float input1' in text, symbol
        assert not any(t in text for t in ('uda_entry', 'Uda32', 'uda_opaque')), symbol
        exports.append(text)

assert len(exports) == 32
Path('flow.c').write_text('\n'.join(exports))
for flags in [['-O0'], ['-O2'], ['-O2', '-fsanitize=undefined', '-fno-sanitize-recover=all']]:
    sp.run(['clang', '-std=gnu11', '-ffp-contract=off', '-Werror=uninitialized', '-I.',
            *flags, Path(__file__).with_name('check.c'), '-o', 'check'], check=True)
    print(' '.join(flags), flush=True)
    sp.run(['./check'], check=True)
