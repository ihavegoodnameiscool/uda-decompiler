struct Base {
    virtual long score(long) const = 0;
};
struct Item : Base {
    long weight;
    unsigned count;
    __attribute__((noinline)) Item(long w, unsigned n) : weight(w), count(n) {}
    __attribute__((noinline)) ~Item();
    long score(long x) const override { return weight * x + count; }
};
static volatile long sink;
Item::~Item() { sink=weight; }
extern "C" __attribute__((noinline)) long evaluate(const Base *p, long x) {
    return p->score(x) + 2;
}
extern "C" __attribute__((noinline)) Item *create(long w, unsigned n) {
    return new Item(w, n);
}
extern "C" long run(long w, unsigned n, long x) {
    Item *p = create(w,n);
    long y = evaluate(p,x);
    delete p;
    return y;
}
extern "C" long local(long w, unsigned n, long x) {
    Item p(w,n);
    return evaluate(&p,x);
}
struct Record { long value; unsigned count; long *data; };
extern "C" __attribute__((noinline)) long sum(Record *p, long i) {
    return p->value + p->count + p->data[i];
}
extern "C" __attribute__((noinline)) long hop(Record *p,long i) {
    return sum(p,i) + 1;
}
extern "C" long write_read(Record *p,long x) {
    p->value=x;
    return hop(p,0);
}

extern "C" __attribute__((noinline)) Record *identity(Record *p) {
    asm volatile("" : : "r"(p) : "memory");
    return p;
}
extern "C" long roundtrip(Record *p, long i) {
    return sum(identity(p),i);
}
struct Other : Base {
    long delta;
    __attribute__((noinline)) Other(long d) : delta(d) {}
    long score(long x) const override { return delta - x; }
};
extern "C" long choose(long w, long x, bool which) {
    Item p(w,1);
    Other q(w);
    return evaluate(which ? static_cast<Base*>(&p) : static_cast<Base*>(&q),x);
}
extern "C" long changed(long w, long x, void (*mutate)(Base*)) {
    Item p(w,1);
    mutate(&p);
    return evaluate(&p,x);
}
extern "C" long twice(long w, long x) {
    Item p(w,2);
    return evaluate(&p,x) + evaluate(&p,x+1);
}

// A plain callback can also be the first entry of a read-only table.
// Its namespace is not evidence of a C++ class or implicit receiver.
namespace Helpers {
__attribute__((noinline)) long adjust(const long *p) { return p[0] + p[1]; }
}
struct Callbacks { long (*fn)(const long *); };
struct Handler { const Callbacks *callbacks; };
static const Callbacks callbacks = { Helpers::adjust };
extern "C" void install(Handler *h) { h->callbacks = &callbacks; }

struct Row { long amount; unsigned units; };
struct Page { Row *rows; unsigned count; };
struct Catalog { Page *page; unsigned count; };
struct Inventory : Base {
    Catalog *catalog;
    unsigned count;
    __attribute__((noinline)) long lookup(long index) const;
    long score(long x) const override { return lookup(x); }
    __attribute__((noinline)) Inventory(Catalog *p, unsigned n) : catalog(p), count(n) {}
};
long Inventory::lookup(long index) const {
    Page *page = catalog->page;
    Row &row = page->rows[index];
    return count + catalog->count + page->count + row.amount + row.units;
}
extern "C" Inventory *inventory(Catalog *p, unsigned n) { return new Inventory(p,n); }
