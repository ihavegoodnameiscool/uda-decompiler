#ifdef __cplusplus
extern "C" {
#endif

typedef unsigned long word;
typedef struct { word first, second; } Pair;
typedef struct { word first, second, total; } Record;

__attribute__((noinline)) Pair make_pair(word a, word b) {
    Pair p = {a + b, a ^ b};
    return p;
}

__attribute__((noinline)) word consume_pair(word a, word b) {
    Pair p = make_pair(a, b);
    return p.first - p.second;
}

__attribute__((noinline)) Record make_record(word a, word b) {
    Record r = {a, b, a + b};
    return r;
}

__attribute__((noinline)) word consume_record(word a, word b) {
    Record r = make_record(a, b);
    return (r.first ^ r.second) + r.total;
}

__attribute__((noinline)) word locals(word a, word b) {
    volatile unsigned slot;
    if (a & 1)
        slot = (unsigned)b;
    else
        slot = (unsigned)(b + 3);
    return consume_pair(a, b) + slot;
}

#ifdef __cplusplus
}
#endif
