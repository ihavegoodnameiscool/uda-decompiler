#ifdef __cplusplus
extern "C" {
static thread_local volatile unsigned long counter = 5;
#else
static _Thread_local volatile unsigned long counter = 5;
#endif
__attribute__((noinline)) unsigned long lookup(unsigned long a, unsigned long b) {
    return (a + counter) ^ b;
}
__attribute__((noinline)) unsigned long outer(unsigned long a, unsigned long b) {
    return lookup(a, b) + 1;
}
#ifdef __cplusplus
}
#endif
