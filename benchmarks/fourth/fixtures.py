"""Generate self-contained, arithmetic-only Mach-O inputs. Run only generated math kernels."""
import subprocess as sp
from pathlib import Path
import sys

uda = Path(sys.argv[1]).resolve()

arm = {
    'diff': 'fabd s0,s0,s1',
    'widefloat': 'fcvtl v0.2d,v0.2s',
    'widefloathi': 'fcvtl2 v0.2d,v0.4s',
    'narrowfloat': 'fcvtn v0.2s,v0.2d',
    'floors': 'frintm v0.2d,v0.2d',
    'maximum': 'fmaxnm v0.2s,v0.2s,v1.2s',
    'bic': 'bic v0.16b,v0.16b,v1.16b',
    'cond': 'fcmp s0,s1; fccmp s1,s2,#4,mi; cset w0,eq',
    'condvs': 'fcmp d0,d1; fccmpe d1,d2,#1,ge; cset w0,vs',
    'condchain': 'fcmp s0,s1; fccmp s1,s2,#1,mi; fccmp s0,s2,#0,vs; cset w0,eq',
    'shl': 'shl v0.4s,v0.4s,#19',
    'shr': 'ushr v0.2d,v0.2d,#9',
    'hi': 'shrn2 v0.4s,v1.2d,#2',
    'narrow': 'xtn v0.4h,v0.4s',
    'wide': 'smull v0.2d,v0.2s,v1.2s',
    'widehi': 'smull2 v0.2d,v0.4s,v1.4s',
    'accwide': 'smlal v0.2d,v1.2s,v2.2s',
    'addwide': 'saddl v0.2d,v0.2s,v1.2s',
    'extend': 'sshll2 v0.2d,v0.4s,#3',
    'imul': 'mul v0.4s,v0.4s,v1.4s',
    'ineg': 'neg v0.4s,v0.4s',
    'zip': 'zip2 v0.4s,v0.4s,v1.4s',
    'unzip': 'uzp1 v0.4s,v0.4s,v1.4s',
    'trn': 'trn2 v0.4s,v0.4s,v1.4s',
    'gtq': 'cmhi v0.2d,v0.2d,v1.2d',
    'floats': 'scvtf v0.4s,v0.4s',
    'sats': 'fcvtzs v0.4s,v0.4s',
    'umov': 'umov w0,v0.b[6]',
    'ceilint': 'fcvtps w0,d0',
    'fromreg': 'scvtf d0,d0',
    'saturate': 'fcvtzs s0,s0',
    'high': 'mov s0,v0.s[3]',
    'shift': 'ushr d0,d0,#32',
    'full': 'ushr d0,d0,#64',
    'ceil': 'frintp d0,d0',
    'floor': 'frintm s0,s0',
    'fix': 'frintz d0,d0',
    'round': 'frinta s0,s0',
    'lt_flag': 'fcmp s0,s1; cset w0,lt',
    'vs_flag': 'fcmp s0,s1; cset w0,vs',
    'eq_flag': 'fcmp s0,s1; cset w0,eq',
    'mul': 'fmul s0,s0,s1',
    'add': 'fadd d0,d0,d1',
    'neg': 'fneg s0,s0',
    'fma': 'fmadd s0,s0,s1,s2',
    'fms': 'fmsub s0,s0,s1,s2',
    'fnma': 'fnmadd s0,s0,s1,s2',
    'fnms': 'fnmsub s0,s0,s1,s2',
    'lt': 'fcmp s0,s1; fcsel s0,s0,s1,mi',
    'ge': 'fcmp d0,d1; fcsel d0,d0,d1,ge',
    'un': 'fcmp d0,#0.0; fcsel d0,d0,d1,vs',
    'cast': 'fcvt d0,s0',
    'from': 'scvtf s0,w0',
    'sat': 'fcvtzs w0,s0',
    'pack': 'fadd v0.4s,v0.4s,v1.4s',
    'acc': 'fmla v0.4s,v1.4s,v2.s[2]',
    'ins': 'mov v0.s[1],v1.s[2]',
    'max': 'fmax s0,s0,s1',
    'maxnum': 'fmaxnm s0,s0,s1',
    'mask': 'fcmgt v0.4s,v0.4s,v1.4s',
    'lane': 'fmul s0,s0,v1.s[2]',
    'dup': 'dup v0.4s,v0.s[3]',
}

x64 = {
    'shr': 'psrlq $2,%xmm0',
    'shl': 'psllq $32,%xmm0',
    'sar': 'psrad $11,%xmm0',
    'zero': 'pslld $32,%xmm0',
    'gt': 'pcmpgtd %xmm1,%xmm0',
    'eq': 'pcmpeqd %xmm1,%xmm0',
    'wide': 'pmuludq %xmm1,%xmm0',
    'packus': 'packuswb %xmm1,%xmm0',
    'packss': 'packssdw %xmm1,%xmm0',
    'diff': 'psubusw %xmm1,%xmm0',
    'lo': 'pshuflw $27,%xmm0,%xmm0',
    'hi': 'pshufhw $27,%xmm0,%xmm0',
    'inter16': 'punpckhwd %xmm1,%xmm0',
    'floats': 'cvtdq2ps %xmm0,%xmm0',
    'truncs': 'cvttps2dq %xmm0,%xmm0',
    'extend': 'cvtps2pd %xmm0,%xmm0',
    'red': 'cvtpd2ps %xmm0,%xmm0',
    'pin': 'pinsrw $5,%edi,%xmm0',
    'get': 'pextrw $3,%xmm0,%eax',
    'bytebits': 'pmovmskb %xmm0,%eax',
    'parity': 'mov $0,%eax; ucomiss %xmm1,%xmm0; setp %al',
    'below': 'mov $0,%eax; ucomiss %xmm1,%xmm0; setb %al',
    'above': 'mov $0,%eax; ucomiss %xmm1,%xmm0; seta %al',
    'eq_flag': 'mov $0,%eax; ucomiss %xmm1,%xmm0; sete %al',
    'mul': 'mulss %xmm1,%xmm0',
    'add': 'addsd %xmm1,%xmm0',
    'min': 'minss %xmm1,%xmm0',
    'cast': 'cvtss2sd %xmm0,%xmm0',
    'sqrt': 'sqrtsd %xmm0,%xmm0',
    'pack': 'addps %xmm1,%xmm0',
    'shuf': 'shufps $0x1b,%xmm1,%xmm0',
    'perm': 'pshufd $0x1b,%xmm0,%xmm0',
    'inter': 'unpckhps %xmm1,%xmm0',
    'mix': 'mulss %xmm1,%xmm0; addps %xmm1,%xmm0',
    'ints': 'paddb %xmm1,%xmm0',
    'mask': 'cmpneqps %xmm1,%xmm0',
    'sign': 'movmskps %xmm0,%eax',
    'from': 'cvtsi2sd %rdi,%xmm0',
    'trunc': 'cvttsd2si %xmm0,%rax',
}

exports = []
for arch, prefix, code in [('arm64', 'arm', arm), ('x86_64', 'x64', x64)]:
    assembly = Path(arch + '.s')
    image = arch + '.dylib'
    lines = ['.text']
    for name, instructions in code.items():
        symbol = f'_{prefix}_{name}'
        lines.extend([f'.globl {symbol}', symbol + ':', *instructions.split('; '), 'ret'])
    assembly.write_text('\n'.join(lines) + '\n')
    sp.run(['clang', '-arch', arch, '-dynamiclib', '-Wl,-no_uuid', assembly, '-o', image],
           check=True)
    for name in code:
        symbol = f'_{prefix}_{name}'
        output = sp.check_output([uda, image, 'decompile', symbol, '--c'], text=True)
        assert symbol + '(' in output and 'uda_opaque' not in output, symbol
        exports.append(output)

Path('export.c').write_text('\n'.join(exports))
for opt in ['-O0', '-O2']:
    sp.run(['clang', '-std=gnu11', opt, '-ffp-contract=off', '-Werror=uninitialized',
            '-I.', Path(__file__).with_name('check.c'), '-o', 'check'], check=True)
    print(len(exports), 'kernels', opt, flush=True)
    sp.run(['./check'], check=True)
