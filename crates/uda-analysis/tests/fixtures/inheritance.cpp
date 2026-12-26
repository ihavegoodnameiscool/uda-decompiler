struct Root { virtual long f(); long x; };
struct Left: virtual Root { long f() override; };
struct Right: virtual Root { virtual long g(); };
struct Both: Left, Right { long f() override; long g() override; };
struct Simple: Root { long f() override; };
long Root::f(){return x;} long Left::f(){return 2;} long Right::g(){return 3;}
long Both::f(){return 4;} long Both::g(){return 5;} long Simple::f(){return 6;}
struct Private: private Root { long f() override; };
long Private::f(){return x + 3;}
struct Other: Root {long f() override;};
long Other::f(){return x + 4;}
struct Repeat: Simple, Other {long f() override;};
long Repeat::f(){return Simple::x + Other::x;}
