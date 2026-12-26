# ARM64 argument and storage audit

## Call through a register-shuffling wrapper

The call below has a bounded argument list. The enclosing function still
has an ellipsis because its own inputs remain open.

### Before

```c
unknown sub_10002003c(ptr<bits64> arg1, record_10e6c90f *arg2, ...) {
    bits64 loaded = load64(arg1);
    bits64 loaded2 = load64((arg1 + 8));
    unknown result = sub_10002ffc4(loaded, loaded2, arg2, ...); /* tail 0x100020048 */
    return result;
}
```

### After

```c
unknown sub_10002003c(ptr<bits64> arg1, record_10e6c90f *arg2, ...) {
    bits64 loaded = load64(arg1);
    bits64 loaded2 = load64((arg1 + 8));
    /* argument count inferred from independent callers */
    return sub_10002ffc4(loaded, loaded2, arg2); /* tail 0x100020048 */
}
```

## Local storage before a terminal call

The byte view keeps both internal addresses and the pointer passed to
the final call. The six indexed words show the observed layout. They
could represent several source objects.

### Before

```c
noreturn sub_1000343c4(bits64 arg1, bits64 arg2, bits64 arg3) {
    u8 frame[64];
    store64((frame + 48), entry_x29);
    store64((frame + 56), entry_x30);
    store64(frame, arg1);
    store64((frame + 8), arg2);
    store64((frame + 16), (frame + 8));
    store64((frame + 24), 0x10002fb20);
    store64((frame + 32), frame);
    store64((frame + 40), 0x10002fb20);
    sub_100034534(0x10003a234, (frame + 16), arg3); /* noreturn 0x1000343f8 */
}
```

### After

```c
noreturn sub_1000343c4(bits64 arg1, bits64 arg2, bits64 arg3) {
    union {
        u8 bytes[48];
        struct {
            bits64 slot_0[6];
        };
    } buffer;
    buffer.slot_0[0] = arg1;
    buffer.slot_0[1] = arg2;
    buffer.slot_0[2] = (buffer.bytes + 8);
    buffer.slot_0[3] = 0x10002fb20;
    buffer.slot_0[4] = buffer.bytes;
    buffer.slot_0[5] = 0x10002fb20;
    sub_100034534(0x10003a234, (buffer.bytes + 16), arg3); /* noreturn 0x1000343f8 */
}
```

## Cross-check against the named build

The stripped run inferred three inputs at the following sites. Each
matched the named run on destination (`0x10002ffc4`), argument registers
(X0 through X2) and reaching sources. The named run identifies the
wrapper as `<str as core::fmt::Display>::fmt`. This comparison uses the
same decompiler and one destination. It does not establish an error rate
for other programs.

| Caller | Call site |
| --- | --- |
| `0x10002003c` | `0x100020048` |
| `0x100025250` | `0x1000252d4` |
| `0x10002533c` | `0x1000253c0` |
| `0x100025428` | `0x1000254a4` |
| `0x10002550c` | `0x100025564` |
| `0x1000255b0` | `0x100025608` |
| `0x100025660` | `0x1000256d0` |
| `0x100025834` | `0x10002588c` |
| `0x1000258e0` | `0x100025970` |
| `0x100025b50` | `0x100025bac` |
| `0x100025e18` | `0x100025ec8` |
| `0x100025fc0` | `0x100026070` |
| `0x10002615c` | `0x100026210` |
| `0x10002615c` | `0x100026260` |
| `0x10002615c` | `0x1000263e8` |
| `0x100027724` | `0x100027c2c` |
| `0x100027d80` | `0x100027f14` |
| `0x100028254` | `0x10002864c` |
| `0x10002887c` | `0x100028910` |
| `0x1000289dc` | `0x100028aa0` |
| `0x100028bfc` | `0x100028c34` |
| `0x100028e60` | `0x100028f04` |
| `0x100028e60` | `0x100028f30` |
| `0x100028e60` | `0x100028f60` |
| `0x100028e60` | `0x100028fe0` |
| `0x10002b220` | `0x10002b22c` |
