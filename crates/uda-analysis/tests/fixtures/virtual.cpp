// Two receivers reach the same virtual call through the same tail wrapper.
struct Shape {
    virtual long first(long) const = 0;
    virtual long second(long) const = 0;
};

struct Box : Shape {
    long first(long x) const override { return x + 4; }
    long second(long x) const override { return 3 * x; }
};

struct Cone : Shape {
    long first(long x) const override { return x - 5; }
    long second(long x) const override { return x - 2; }
};

static const Box box;
static const Cone cone;

extern "C" __attribute__((noinline)) long apply(const Shape *shape, long v) {
    return shape->second(v) + 1;
}
extern "C" __attribute__((noinline)) long pass(const Shape *shape, long v) {
    return apply(shape, v);
}
extern "C" long run(long v) { return pass(&box, v); }
extern "C" long other(long v) { return pass(&cone, v); }
extern "C" long both(long v) { return pass(&box, v) + pass(&cone, v); }
