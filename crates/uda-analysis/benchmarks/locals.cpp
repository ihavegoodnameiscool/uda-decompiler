// Source-only comparison fixtures. No runtime or standard library required.
extern "C" unsigned cpp_bytes(unsigned x, unsigned y) {
    volatile unsigned long long word = (static_cast<unsigned long long>(y) << 32) | x;
    auto p = reinterpret_cast<volatile unsigned char*>(&word);
    return p[1] + p[6] + (static_cast<unsigned>(p[7]) << 8);
}

extern "C" unsigned cpp_pair(unsigned x, unsigned y) {
    struct Pair { unsigned a, b; };
    volatile Pair local;
    local.b = y;
    if (x < y) local.a = x + y;
    else local.a = x ^ y;
    return local.a - local.b;
}
