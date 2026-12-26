// Independent scalar inputs for the C export smoke test.
typedef unsigned int u32;
u32 weighted(const unsigned char *p, u32 n) {
    u32 sum = 0;
    for (u32 i = 0; i < n; ++i) {
        if (p[i] == 0) break;
        sum += p[i] * (i + 1);
    }
    return sum;
}

u32 clamp(int n, u32 ceiling) {
    if (n < 0) return 0;
    return (u32)n > ceiling ? ceiling : (u32)n;
}

u32 pick(const unsigned char **table, u32 offset) {
    return (*table)[offset];
}

u32 checksum(u32 seed, unsigned char *out, u32 n) {
    if (n == 0) return seed;
    do {
        seed = seed * 31 + *out;
        *out++ = (unsigned char)(seed >> 8);
    } while (--n);
    return seed;
}
