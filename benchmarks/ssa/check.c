#include <stdint.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include "flow.c"

typedef union { float f; uint32_t u; } Bits;
static uint32_t seed = 0x92ac2ae9;
static float sample(unsigned i) {
    static const uint32_t edges[] = {0,0x80000000,1,0x80000001,0x7f800000,0xff800000,
                                     0x7fc12345,0x7f812345,0x3f800000,0xbf800000};
    seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5;
    return (Bits){.u = i < 10 ? edges[i] : seed}.f;
}
#define CHECK(expr, expected) do { \
    float got = (expr), want = (expected); \
    if (!((isnan(got) && isnan(want)) || (Bits){.f=got}.u == (Bits){.f=want}.u)) { \
        fprintf(stderr, "%s group %u got %a expected %a\n", #expr, i, got, want); abort(); \
    } \
} while (0)
int main(void) {
    for (unsigned i = 0; i < 65536; ++i) {
        float x = sample(i<100 ? i/10 : i), y = sample(i<100 ? i%10 : i);
        CHECK(_arm_cc_eq(x,y), x==y ? 1 : -1);
        CHECK(_arm_cc_ne(x,y), x!=y ? 1 : -1);
        CHECK(_arm_cc_mi(x,y), x<y ? 1 : -1);
        CHECK(_arm_cc_pl(x,y), !(x<y) ? 1 : -1);
        CHECK(_arm_cc_vs(x,y), isunordered(x,y) ? 1 : -1);
        CHECK(_arm_cc_vc(x,y), !isunordered(x,y) ? 1 : -1);
        CHECK(_arm_cc_hi(x,y), !(x<=y) ? 1 : -1);
        CHECK(_arm_cc_ls(x,y), x<=y ? 1 : -1);
        CHECK(_arm_cc_ge(x,y), x>=y ? 1 : -1);
        CHECK(_arm_cc_lt(x,y), !(x>=y) ? 1 : -1);
        CHECK(_arm_cc_gt(x,y), x>y ? 1 : -1);
        CHECK(_arm_cc_le(x,y), !(x>y) ? 1 : -1);
        CHECK(_arm_cc_lo(x,y), x<y ? 1 : -1);
        CHECK(_arm_cc_hs(x,y), !(x<y) ? 1 : -1);
        CHECK(_x64_cc_e(x,y,1,-1), isunordered(x,y) || x==y ? 1 : -1);
        CHECK(_x64_cc_ne(x,y,1,-1), !isunordered(x,y) && x!=y ? 1 : -1);
        CHECK(_x64_cc_a(x,y,1,-1), x>y ? 1 : -1);
        CHECK(_x64_cc_ae(x,y,1,-1), x>=y ? 1 : -1);
        CHECK(_x64_cc_b(x,y,1,-1), !(x>=y) ? 1 : -1);
        CHECK(_x64_cc_be(x,y,1,-1), !(x>y) ? 1 : -1);
        CHECK(_x64_cc_p(x,y,1,-1), isunordered(x,y) ? 1 : -1);
        CHECK(_x64_cc_np(x,y,1,-1), !isunordered(x,y) ? 1 : -1);
        float delta = x < y ? x + y : x - y;
        CHECK(_arm_diamond(x,y), delta * delta);
        CHECK(_x64_diamond(x,y), delta * delta);
        CHECK(_arm_edge(x,y), (x>=y ? x : -y) + y);
        CHECK(_x64_edge(x,y), (x>=y ? x : y) + y);
        CHECK(_arm_snapshot(x,y), x<y ? -x : y);
        CHECK(_arm_chain(x,y), (x*y)/(x-y));
        CHECK(_x64_chain(x,y), (x*y)/(x-y));
        CHECK(_arm_reuse(x,y), (x-y)*(x-y));
        int n = (int)(i%17) - 2;
        float a = x, b = x;
        for (int j=0; j<(n>0?n:1); ++j) {
            a += 1;
            b = b < 0 ? b+1 : b-1;
        }
        CHECK(_arm_loop(x,n), a);
        CHECK(_arm_nested(x,n), b);
    }
    puts("32 SSA kernels passed 65536 input groups");
}
