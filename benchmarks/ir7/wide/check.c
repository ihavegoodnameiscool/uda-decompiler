#include <stdint.h>
#include <limits.h>
#include <stdio.h>
#include "reference.c"
#include <setjmp.h>
static jmp_buf fault;
// Observe the generated fault paths without crashing the test runner.
#define __builtin_trap() longjmp(fault, 1)
#include "export.c"
#undef __builtin_trap
#define EXPECT_FAULT(expr) do { if (!setjmp(fault)) { (void)(expr); return __LINE__; } } while (0)
static int check_faults(void) {
    EXPECT_FAULT(_uquot(1,0));
    EXPECT_FAULT(_squot(1,0));
    EXPECT_FAULT(_squot(INT64_MIN,-1));
    EXPECT_FAULT(_uquot32(1,0));
    EXPECT_FAULT(_squot32(1,0));
    EXPECT_FAULT(_squot32(INT32_MIN,-1));
    EXPECT_FAULT(uda_x86_udiv64__uquot(5,0,5));
    EXPECT_FAULT(uda_x86_udiv32__uquot32(3,0,3));
    EXPECT_FAULT(uda_x86_idiv64__squot(0,1ULL<<63,1));
    EXPECT_FAULT(uda_x86_idiv32__squot32(0,1U<<31,1));
    if (uda_x86_udiv64__uquot(4,UINT64_MAX,5)!=UINT64_MAX ||
        uda_x86_udiv32__uquot32(2,UINT32_MAX,3)!=UINT32_MAX) return __LINE__;
    return 0;
}
static uint64_t seed = 0x5646883f73dec714ULL;
static uint64_t next_input(void) {
    seed ^= seed << 13;
    seed ^= seed >> 7;
    seed ^= seed << 17;
    return seed;
}
int main(void) {
    const uint64_t edge[] = {0,1,2,3,7,INT32_MAX,UINT32_MAX,1ULL<<32,
        (1ULL<<32)+1,INT64_MAX,1ULL<<63,(1ULL<<63)+1,UINT64_MAX-1,UINT64_MAX};
    const unsigned n = sizeof(edge)/sizeof(edge[0]);
    for (unsigned i=0;i<n*n+65536;++i) {
        uint64_t a=i<n*n?edge[i/n]:next_input();
        uint64_t b=i<n*n?edge[i%n]:next_input();
        if (i>=n*n && i%4==1) {a=(uint32_t)a;b=(uint32_t)b;}
        if (i>=n*n && i%4==2) b=edge[i%n];
        int64_t x=(int64_t)a,y=(int64_t)b;
        int32_t m=(int32_t)a,k=(int32_t)b;
        if ((uint32_t)b && uquot32(a,b)!=(uint32_t)_uquot32(a,b)) return 4;
        if (k && !(m==INT32_MIN && k==-1) && squot32(m,k)!=(int32_t)_squot32(m,k)) return 5;
        if (uhigh(a,b)!=_uhigh(a,b) || shigh(x,y)!=_shigh(x,y)) return 1;
        if (b && (uquot(a,b)!=_uquot(a,b) || umod(a,b)!=_umod(a,b))) return 2;
        if (y && !(x==INT64_MIN && y==-1) &&
            (squot(x,y)!=(int64_t)_squot(x,y) || smod(x,y)!=(int64_t)_smod(x,y))) return 3;
    }
    int err=check_faults();
    if (err) return err;
    puts("65732 input pairs, 10 fault paths and 2 quotient boundaries passed");
}
