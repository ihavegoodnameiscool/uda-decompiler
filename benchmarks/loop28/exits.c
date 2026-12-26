extern void abort(void) __attribute__((noreturn));

void setter(unsigned *p, unsigned n) {
    p[1] = n;
}

unsigned getter(unsigned *p) {
    if (!p) abort();
    return p[1];
}

unsigned update(unsigned *p, unsigned n) {
    p[1] = n;
    return n;
}

typedef struct { unsigned long a, b; } two;

two pair(unsigned long *p, unsigned long n) {
    return (two){p[0] - n, p[1]};
}

// Supply caller evidence that both integer result registers are consumed.
unsigned long use(unsigned long *p, unsigned long n) {
    two x = pair(p, n);
    return x.b - x.a;
}
