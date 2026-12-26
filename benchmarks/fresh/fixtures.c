// Original deterministic, bounded, one-argument functions. No data pointers.
typedef unsigned long long U;
U clamp(U x) { if(x < 17) return 17; if(x > 321) return 321; return x; }
U mix(U x) { return (x * 0x9e3779b9ULL) ^ (x >> 7); }
U count(U x) { U n=0; while(x){ n += x&1; x >>= 1; } return n; }
U select_value(U x) { if((x & 3) == 2 && (x>1024 || (x & 128))) return x+7; return x-2; }
U status(U x) { return ((x & 127) != 1) << 4; }
U step(U x) { switch(x&3){case 0:return x+2;case 1:return x^53;case 2:return x*3;default:return x-99;} }
U reduce(U x) { U n=0; do { if((x&7)==3) return n; n += (x&31); x >>= 3; } while(x); return n; }
U series(U x) { U r=1; for(U i=0;i<(x&15);++i) {if(i==7) continue; r=r*5+i;} return r; }
int main(void){return 0;}
