# ARM64 stack recovery audit

Each row marks a change from partial SSA to typed SSA for the same entry
address in the same build. Each build contains 585 entries. All other
classifications stayed the same. Recorded call metadata matched the previous
run for every entry. A typed body can still contain unknown types.

## Example from the stripped build

The allocation in `sub_10000e938` occurs on only one path. The pointer
passed to `posix_memalign` and the subsequent load refer to the same eight
bytes. The two matched register saves and restores disappear.

### Before

```c
bits64 sub_10000e938(u64 arg1, u64 arg2) {
    if (((arg2 > 16)) || ((arg2 > arg1))) {
        if (arg2 <= 0x80000000) {
            ptr<bits64> frame = entry_sp - 32;
            store64((frame + 16), entry_x29);
            store64((frame + 24), entry_x30);
            store64((frame + 8), 0);
            i32 result2 = posix_memalign((frame + 8), ((arg2 > 8) ? arg2 : 8), arg1); /* 0x10000e988 */
            bits64 loaded = load64((frame + 8));
            bits64 loaded2 = load64((frame + 16));
            bits64 loaded3 = load64((frame + 24));
            return ((result2 == 0) ? loaded : 0);
        } else {
            return 0;
        }
    } else {
        return malloc(arg1); /* tail 0x10000e950 */
    }
}
```

### After

```c
bits64 sub_10000e938(u64 arg1, u64 arg2) {
    u8 buffer[16];
    if (((arg2 > 16)) || ((arg2 > arg1))) {
        if (arg2 <= 0x80000000) {
            store64((buffer + 8), 0);
            i32 result2 = posix_memalign((buffer + 8), ((arg2 > 8) ? arg2 : 8), arg1); /* 0x10000e988 */
            bits64 loaded = load64((buffer + 8));
            return ((result2 == 0) ? loaded : 0);
        } else {
            return 0;
        }
    } else {
        return malloc(arg1); /* tail 0x10000e950 */
    }
}
```

## Changed addresses

| Address | Stripped | Named |
| --- | --- | --- |
| `0x100000a08` | yes | yes |
| `0x1000010e0` | yes | yes |
| `0x100001344` | yes | — |
| `0x100002350` | yes | yes |
| `0x10000386c` | yes | yes |
| `0x1000039cc` | yes | yes |
| `0x100003ae4` | yes | yes |
| `0x100004ab8` | yes | yes |
| `0x100006e7c` | yes | yes |
| `0x10000a120` | yes | yes |
| `0x10000a7cc` | yes | yes |
| `0x10000ae80` | yes | yes |
| `0x10000b664` | yes | yes |
| `0x10000bd7c` | yes | yes |
| `0x10000c57c` | yes | yes |
| `0x10000d8b8` | yes | yes |
| `0x10000e4b0` | yes | yes |
| `0x10000e7e4` | yes | yes |
| `0x10000e938` | yes | yes |
| `0x10000e9a8` | yes | yes |
| `0x10000eab4` | yes | yes |
| `0x10000ead4` | yes | yes |
| `0x10000f790` | yes | yes |
| `0x10000f9ac` | yes | yes |
| `0x10000fe2c` | — | yes |
| `0x100010e40` | yes | yes |
| `0x1000137dc` | yes | yes |
| `0x10001902c` | yes | yes |
| `0x10001a2b0` | — | yes |
| `0x10001a478` | yes | yes |
| `0x10001f608` | yes | yes |
| `0x10001fac0` | yes | yes |
| `0x100020ad0` | yes | yes |
| `0x10002109c` | — | yes |
| `0x10002148c` | — | yes |
| `0x1000221d4` | — | yes |
| `0x100024848` | yes | yes |
| `0x100024990` | yes | yes |
| `0x100024a28` | yes | yes |
| `0x100024dec` | yes | yes |
| `0x1000251f0` | yes | — |
| `0x100025cc0` | — | yes |
| `0x1000264b0` | yes | yes |
| `0x100028254` | — | yes |
| `0x10002ae48` | yes | yes |
| `0x10002af60` | yes | yes |
| `0x10002afd4` | yes | yes |
| `0x10002b104` | — | yes |
| `0x100032fd4` | yes | yes |
| `0x1000330e0` | yes | yes |
| `0x1000331e0` | — | yes |
| `0x10003327c` | — | yes |
| `0x10003373c` | yes | yes |
| `0x1000337a4` | yes | yes |
| `0x10003380c` | yes | yes |
| `0x100033874` | yes | yes |
| `0x1000338dc` | yes | yes |
| `0x100033944` | yes | yes |
| `0x1000339ac` | yes | yes |
| `0x100033a14` | yes | yes |
| `0x100033a7c` | yes | yes |
| `0x100033ae4` | yes | yes |
| `0x100033b4c` | yes | yes |
| `0x100033c6c` | yes | yes |
| `0x100034050` | yes | yes |
| `0x10003414c` | — | yes |
| `0x10003429c` | yes | yes |
| `0x1000342c4` | yes | yes |
