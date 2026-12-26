// Independent arithmetic oracle for the little-endian fixture register bits.
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include "export.c"
typedef union {
    unsigned __int128 raw;
    uint32_t u[4];
    uint8_t bytes[16];
    uint16_t h[8];
    uint64_t q[2];
    float f[4];
    double d[2];
} V;
static uint32_t seed = 123456789;
static uint32_t random_word(void) {
    seed ^= seed << 13;
    seed ^= seed >> 17;
    seed ^= seed << 5;
    return seed;
}
static int same(double x, double y) {
    return (isnan(x) && isnan(y)) || (x == y && signbit(x) == signbit(y));
}
#define CHECK(expr)                                                                                        \
    do {                                                                                                   \
        if (!(expr)) {                                                                                     \
            fprintf(stderr, "input %d failed %s\n", i, #expr);                                             \
            return 1;                                                                                      \
        }                                                                                                  \
    } while (0)
int main(void) {
    const float edges[] = {
        0.f,       -0.f,       1,       -1,       INFINITY,       -INFINITY,       NAN,
        0x1p-149f, -0x1p-126f, 0x1p31f, -0x1p31f, 0x1.fffffep30f, 0x1.fffffep127f, 0x1.000002p0f};
    for (int i = 0; i < 65536; i++) {
        V a, b, c;
        for (int k = 0; k < 4; k++) {
            a.u[k] = random_word();
            b.u[k] = random_word();
            c.u[k] = random_word();
            if (i < 196) {
                a.f[k] = edges[i / 14];
                b.f[k] = edges[i % 14];
                c.f[k] = -1;
            }
        }
        float x = a.f[0], y = b.f[0], z = c.f[0];
        double d = a.d[0], e = b.d[0];
        if (i < 196) {
            d = x;
            e = y;
        }
        CHECK(_arm_high(a.raw) == a.u[3]);
        CHECK(_arm_shift(a.raw) == a.u[1]);
        CHECK(_arm_full() == 0);
        CHECK(same(_arm_ceil(d), ceil(d)));
        CHECK(same(_arm_floor(x), floorf(x)));
        CHECK(same(_arm_fix(d), trunc(d)));
        CHECK(same(_arm_round(x), roundf(x)));
        CHECK(same(_arm_mul(x, y), x * y));
        CHECK(same(_x64_mul(x, y), x * y));
        CHECK(same(_arm_add(d, e), d + e));
        CHECK(same(_x64_add(d, e), d + e));
        CHECK(same(_arm_neg(x), -x));
        CHECK(same(_x64_sqrt(d), sqrt(d)));
        CHECK(same(_arm_fma(x, y, z), fmaf(x, y, z)));
        CHECK(same(_arm_fms(x, y, z), fmaf(-x, y, z)));
        CHECK(same(_arm_fnma(x, y, z), fmaf(-x, y, -z)));
        CHECK(same(_arm_fnms(x, y, z), fmaf(x, y, -z)));
        const int unordered = isnan(x) || isnan(y);
        CHECK(same(_arm_diff(x, y), fabsf(x - y)));
        CHECK(_arm_bic(a.raw, b.raw) == (a.raw & ~b.raw));
        V wf = {_arm_widefloat(a.raw)}, wh = {_arm_widefloathi(a.raw)}, nf = {_arm_narrowfloat(a.raw)};
        V floors = {_arm_floors(a.raw)}, maxima = {_arm_maximum(a.raw, b.raw)};
        for (int k = 0; k < 2; k++) {
            CHECK(same(wf.d[k], a.f[k]));
            CHECK(same(wh.d[k], a.f[k + 2]));
            CHECK(same(nf.f[k], (float)a.d[k]));
            CHECK(same(floors.d[k], floor(a.d[k])));
            CHECK(same(maxima.f[k], _arm_maxnum(a.f[k], b.f[k])));
        }
        CHECK(nf.q[1] == 0 && maxima.q[1] == 0);
        CHECK(_arm_cond(x, y, z) == (x < y ? y == z : 1));
        CHECK(_arm_condvs(d, e, z) == (d >= e ? isnan(z) : 1));
        CHECK(_arm_condchain(x, y, z) == ((!(x < y) || isnan(z)) && x == z));
        CHECK(_arm_lt_flag(x, y) == (unordered || x < y));
        CHECK(_arm_vs_flag(x, y) == unordered);
        CHECK(_arm_eq_flag(x, y) == (x == y));
        CHECK(_x64_below(x, y) == (unordered || x < y));
        CHECK(_x64_above(x, y) == (x > y));
        CHECK(_x64_eq_flag(x, y) == (unordered || x == y));
        CHECK(same(_arm_lt(x, y), x < y ? x : y));
        CHECK(same(_arm_ge(d, e), d >= e ? d : e));
        CHECK(same(_arm_un(d, e), isnan(d) ? d : e));
        CHECK(same(_x64_min(x, y), x < y ? x : y));
        float maximum = (x == 0 && y == 0) ? (signbit(x) ? y : x) : fmaxf(x, y);
        CHECK(same(_arm_max(x, y), isnan(x) || isnan(y) ? NAN : maximum));
        const int signaling = (isnan(x) && !(a.u[0] & 0x400000)) || (isnan(y) && !(b.u[0] & 0x400000));
        CHECK(same(_arm_maxnum(x, y), signaling ? NAN : maximum));
        CHECK(same(_arm_cast(x), x));
        CHECK(same(_x64_cast(x), x));
        CHECK(same(_arm_from(a.u[0]), (float)(int32_t)a.u[0]));
        CHECK(same(_x64_from((uint64_t)a.raw), (double)(int64_t)a.raw));
        CHECK(_arm_sat(x) == (isnan(x)        ? 0
                              : x >= 0x1p31f  ? INT32_MAX
                              : x <= -0x1p31f ? INT32_MIN
                                              : (int32_t)x) *
                                 1u);
        CHECK(_x64_trunc(d) == (uint64_t)(d >= -0x1p63 && d < 0x1p63 ? (int64_t)d : INT64_MIN));
        V p = {_arm_pack(a.raw, b.raw)}, q = {_x64_pack(a.raw, b.raw)}, mix = {_x64_mix(a.raw, b.raw)};
        V acc = {_arm_acc(a.raw, b.raw, c.raw)}, dup = {_arm_dup(a.raw)}, ins = {_arm_ins(a.raw, b.raw)};
        V sh = {_x64_shuf(a.raw, b.raw)}, perm = {_x64_perm(a.raw)}, inter = {_x64_inter(a.raw, b.raw)};
        V gt = {_arm_mask(a.raw, b.raw)}, ne = {_x64_mask(a.raw, b.raw)}, sum = {_x64_ints(a.raw, b.raw)};
        CHECK(same(_arm_lane(a.raw, b.raw), x * b.f[2]));
        V shl = {_arm_shl(a.raw)}, shr = {_arm_shr(a.raw)}, hi = {_arm_hi(a.raw, b.raw)};
        V narrow = {_arm_narrow(a.raw)}, mul = {_arm_imul(a.raw, b.raw)}, neg = {_arm_ineg(a.raw)};
        V low = {_arm_wide(a.raw, b.raw)}, high = {_arm_widehi(a.raw, b.raw)},
          accum = {_arm_accwide(a.raw, b.raw, c.raw)};
        V addwide = {_arm_addwide(a.raw, b.raw)}, ext = {_arm_extend(a.raw)};
        V zip = {_arm_zip(a.raw, b.raw)}, unzip = {_arm_unzip(a.raw, b.raw)},
          trn = {_arm_trn(a.raw, b.raw)};
        V gtq = {_arm_gtq(a.raw, b.raw)}, floated = {_arm_floats(a.raw)}, sat = {_arm_sats(a.raw)};
        V sr = {_x64_shr(a.raw)}, sl = {_x64_shl(a.raw)}, ar = {_x64_sar(a.raw)}, zero = {_x64_zero(a.raw)};
        V signedgt = {_x64_gt(a.raw, b.raw)}, eq = {_x64_eq(a.raw, b.raw)},
          even = {_x64_wide(a.raw, b.raw)};
        V packed = {_x64_packus(a.raw, b.raw)}, ss = {_x64_packss(a.raw, b.raw)},
          satdiff = {_x64_diff(a.raw, b.raw)};
        V lo16 = {_x64_lo(a.raw)}, hi16 = {_x64_hi(a.raw)}, inter16 = {_x64_inter16(a.raw, b.raw)};
        V intf = {_x64_floats(a.raw)}, ftoi = {_x64_truncs(a.raw)}, extf = {_x64_extend(a.raw)},
          reduced = {_x64_red(a.raw)};
        V pin = {_x64_pin(a.raw, c.u[0])};
        CHECK(_x64_get(a.raw) == a.h[3]);
        CHECK(_arm_umov(a.raw) == a.bytes[6]);
        CHECK(_arm_ceilint(d) == (uint32_t)(isnan(d)       ? 0
                                            : d >= 0x1p31  ? INT32_MAX
                                            : d <= -0x1p31 ? INT32_MIN
                                                           : (int32_t)ceil(d)));
        CHECK(same(_arm_fromreg(a.raw), (double)(int64_t)a.q[0]));
        CHECK(_arm_saturate(x) == _arm_sat(x));
        CHECK(_x64_parity(x, y) == unordered);
        CHECK(zero.raw == 0);
        CHECK(narrow.q[1] == 0);
        CHECK(hi.q[0] == a.q[0]);
        unsigned mask = 0;
        for (int j = 0; j < 16; j++) {
            mask |= (a.bytes[j] >> 7) << j;
            int value = (int16_t)((j < 8 ? a : b).h[j % 8]);
            CHECK(packed.bytes[j] == (value < 0 ? 0 : value > 255 ? 255 : value));
        }
        CHECK(_x64_bytebits(a.raw) == mask);
        for (int j = 0; j < 8; j++) {
            CHECK(pin.h[j] == (j == 5 ? c.h[0] : a.h[j]));
            CHECK(lo16.h[j] == a.h[j < 4 ? 3 - j : j]);
            CHECK(hi16.h[j] == a.h[j >= 4 ? 11 - j : j]);
            CHECK(inter16.h[j] == (j % 2 ? b : a).h[4 + j / 2]);
            int value = (int32_t)(j < 4 ? a : b).u[j % 4];
            CHECK(ss.h[j] == (uint16_t)(value < INT16_MIN   ? INT16_MIN
                                        : value > INT16_MAX ? INT16_MAX
                                                            : value));
            CHECK(satdiff.h[j] == (a.h[j] > b.h[j] ? a.h[j] - b.h[j] : 0));
        }
        for (int j = 0; j < 4; j++) {
            CHECK(shl.u[j] == (a.u[j] << 19));
            CHECK(ar.u[j] == (uint32_t)((int32_t)a.u[j] >> 11));
            CHECK(signedgt.u[j] == -(uint32_t)((int32_t)a.u[j] > (int32_t)b.u[j]));
            CHECK(eq.u[j] == -(uint32_t)(a.u[j] == b.u[j]));
            CHECK(mul.u[j] == a.u[j] * b.u[j]);
            CHECK(neg.u[j] == 0u - a.u[j]);
            CHECK(narrow.h[j] == a.h[j * 2]);
            CHECK(zip.u[j] == (j % 2 ? b : a).u[2 + j / 2]);
            CHECK(unzip.u[j] == (j >= 2 ? b : a).u[(j % 2) * 2]);
            CHECK(trn.u[j] == (j % 2 ? b : a).u[(j / 2) * 2 + 1]);
            CHECK(same(floated.f[j], (float)(int32_t)a.u[j]));
            CHECK(same(intf.f[j], (float)(int32_t)a.u[j]));
            CHECK(sat.u[j] == _arm_sat(a.f[j]));
            CHECK(ftoi.u[j] ==
                  (uint32_t)(a.f[j] >= -0x1p31f && a.f[j] < 0x1p31f ? (int32_t)a.f[j] : INT32_MIN));
            CHECK(same(reduced.f[j], j >= 2 ? 0 : (float)a.d[j]));
        }
        for (int j = 0; j < 2; j++) {
            int64_t aj = (int32_t)a.u[j], bj = (int32_t)b.u[j], cj = (int32_t)c.u[j];
            CHECK(shr.q[j] == a.q[j] >> 9);
            CHECK(hi.u[2 + j] == (uint32_t)(b.q[j] >> 2));
            CHECK(low.q[j] == (uint64_t)(aj * bj));
            CHECK(high.q[j] == (uint64_t)((int64_t)(int32_t)a.u[j + 2] * (int32_t)b.u[j + 2]));
            CHECK(accum.q[j] == a.q[j] + (uint64_t)(bj * cj));
            CHECK(addwide.q[j] == (uint64_t)(aj + bj));
            CHECK(ext.q[j] == ((uint64_t)(int64_t)(int32_t)a.u[j + 2] << 3));
            CHECK(gtq.q[j] == -(uint64_t)(a.q[j] > b.q[j]));
            CHECK(sr.q[j] == a.q[j] >> 2);
            CHECK(sl.q[j] == a.q[j] << 32);
            CHECK(even.q[j] == (uint64_t)a.u[j * 2] * b.u[j * 2]);
            CHECK(same(extf.d[j], a.f[j]));
        }
        unsigned signs = 0;
        for (int j = 0; j < 4; j++) {
            signs |= (a.u[j] >> 31) << j;
            CHECK(same(p.f[j], a.f[j] + b.f[j]));
            CHECK(same(q.f[j], a.f[j] + b.f[j]));
            CHECK(same(mix.f[j], (j ? a.f[j] : x * y) + b.f[j]));
            CHECK(same(acc.f[j], fmaf(b.f[j], c.f[2], a.f[j])));
            CHECK(dup.u[j] == a.u[3]);
            CHECK(ins.u[j] == (j == 1 ? b.u[2] : a.u[j]));
            CHECK(sh.u[j] == (j < 2 ? a : b).u[3 - j]);
            CHECK(perm.u[j] == a.u[3 - j]);
            CHECK(inter.u[j] == (j % 2 ? b : a).u[2 + j / 2]);
            CHECK(gt.u[j] == -(uint32_t)(a.f[j] > b.f[j]));
            CHECK(ne.u[j] == -(uint32_t)(a.f[j] != b.f[j]));
        }
        CHECK(_x64_sign(a.raw) == signs);
        for (int j = 0; j < 16; j++)
            CHECK(sum.bytes[j] == (uint8_t)(a.bytes[j] + b.bytes[j]));
    }
    puts("All kernels passed 65536 input groups");
}
