//! Version 8. The same functions are compiled for inspection and used as oracles.
//! All arithmetic has explicit wrapping semantics at every optimization level.
#![allow(dead_code)]

#[inline(never)]
pub extern "C" fn affine(x: u32, y: u32) -> u32 {
    x.wrapping_mul(7).wrapping_add(y).wrapping_sub(13)
}
#[inline(never)]
pub extern "C" fn signed_min(x: u32, y: u32) -> u32 {
    if (x as i32) < (y as i32) { x } else { y }
}
#[inline(never)]
pub extern "C" fn unsigned_max(x: u32, y: u32) -> u32 {
    if x > y { x } else { y }
}
#[inline(never)]
pub extern "C" fn masked(x: u32, y: u32) -> u32 {
    ((x ^ y) & 255) | (y << 12)
}
#[inline(never)]
pub extern "C" fn threshold(x: u32, y: u32) -> u32 {
    if x > 100 {
        x.wrapping_sub(y)
    } else {
        x.wrapping_add(2)
    }
}
#[inline(never)]
pub extern "C" fn diamond(x: u32, y: u32) -> u32 {
    let v = if x & 1 != 0 { x ^ y } else { x.wrapping_mul(y) };
    v.wrapping_add(7)
}
#[inline(never)]
pub extern "C" fn predicate(x: u32, y: u32) -> u32 {
    u32::from((x as i32) >= (y as i32))
}
#[inline(never)]
pub extern "C" fn cascade(x: u32, y: u32) -> u32 {
    if x == 0 {
        y
    } else if y > 4 {
        x.wrapping_sub(1)
    } else {
        x ^ y
    }
}
#[inline(never)]
pub extern "C" fn recurrence(mut x: u32, y: u32) -> u32 {
    let mut n = y & 15;
    while n != 0 {
        x = x.wrapping_mul(33) ^ n;
        n = n.wrapping_sub(1);
    }
    x
}
#[inline(never)]
pub extern "C" fn compose(x: u32, y: u32) -> u32 {
    let a = affine(x, y);
    let b = threshold(y, x);
    a.wrapping_add(b)
}
#[inline(never)]
pub extern "C" fn read_field(fields: &[u32; 2], y: u32) -> u32 {
    fields[1].wrapping_add(y)
}
#[inline(never)]
pub extern "C" fn write_field(fields: &mut [u32; 2], y: u32) -> u32 {
    fields[0] = fields[1] ^ y;
    y.wrapping_add(1)
}

#[inline(never)]
// Keep the shifts visible at O0 (rotate_right lowers to an out-of-line helper).
#[allow(clippy::manual_rotate)]
pub extern "C" fn rotate_mix(x: u32, y: u32) -> u32 {
    ((x >> 7) | (x << 25)) ^ ((y << 9) | (y >> 23))
}
#[inline(never)]
pub extern "C" fn counts(x: u32, y: u32) -> u32 {
    x.leading_zeros().wrapping_add(y.trailing_zeros())
}
#[inline(never)]
pub extern "C" fn reverse_mix(x: u32, y: u32) -> u32 {
    x.reverse_bits() ^ y.swap_bytes()
}
#[inline(never)]
pub extern "C" fn insert_field(x: u32, y: u32) -> u32 {
    (x & !0x00fff000) | ((y & 0xfff) << 12)
}
#[inline(never)]
pub extern "C" fn shift_mix(x: u32, y: u32) -> u32 {
    x.wrapping_shl(y) ^ y.wrapping_shr(x)
}
#[inline(never)]
pub extern "C" fn choose(x: u32, y: u32) -> u32 {
    match x {
        4 => y.wrapping_add(1),
        14 => y ^ 17,
        29 => y.wrapping_mul(3),
        _ => y.wrapping_sub(1),
    }
}
#[inline(never)]
pub extern "C" fn conditional_sum(x: u32, y: u32) -> u32 {
    let mut n = x & 7;
    let mut total = y;
    while n != 0 {
        if total & 1 == 0 {
            total = total.wrapping_add(n);
        } else {
            total ^= n;
        }
        n = n.wrapping_sub(1);
    }
    total
}
#[inline(never)]
pub extern "C" fn signed_shift(x: u32, y: u32) -> u32 {
    ((x as i32) >> 11) as u32 ^ y
}

#[repr(C)]
pub struct Item {
    pub weight: u64,
    pub count: u32,
}

#[inline(never)]
pub extern "C" fn record_score(item: &Item, multiplier: u32) -> u64 {
    item.weight
        .wrapping_mul(multiplier as u64)
        .wrapping_add(item.count as u64)
}

#[inline(never)]
pub extern "C" fn record_update(item: &mut Item, value: u32) -> u64 {
    item.count = item.count.wrapping_add(value);
    item.weight = item.weight.wrapping_add(item.count as u64);
    item.weight ^ item.count as u64
}

#[inline(never)]
pub extern "C" fn nested_fold(mut x: u32, y: u32) -> u32 {
    let mut outer = (y & 3) + 1;
    while outer > 0 {
        let mut inner = ((y >> 3) & 3) + 1;
        while inner > 0 {
            x = x.wrapping_mul(7) ^ inner ^ outer;
            inner = inner.wrapping_sub(1);
        }
        outer = outer.wrapping_sub(1);
    }
    x
}

#[inline(never)]
pub extern "C" fn split_return(mut x: u32, y: u32) -> u32 {
    let mut n = y & 7;
    while n != 0 {
        if x == y {
            return n;
        }
        x = if x & 1 == 0 {
            x >> 1
        } else {
            x.wrapping_mul(3).wrapping_add(1)
        };
        n = n.wrapping_sub(1);
    }
    x
}

#[inline(never)]
pub extern "C" fn across_call(x: u32, y: u32) -> u32 {
    let saved = (x ^ y).wrapping_mul(17);
    let mid = affine(y, x);
    if mid & 4 != 0 {
        saved ^ mid
    } else {
        threshold(mid, saved)
    }
}

#[inline(never)]
pub extern "C" fn merged_call(x: u32, y: u32) -> u32 {
    let mid = if x < y { affine(x, y) } else { threshold(y, x) };
    mid.wrapping_add(x ^ y)
}

#[inline(never)]
pub extern "C" fn record_merge(item: &mut Item, value: u32) -> u64 {
    if value > item.count {
        item.count = value.wrapping_sub(item.count);
    } else {
        item.count ^= value;
    }
    item.weight = item.weight.wrapping_add(item.count as u64);
    item.weight
}

#[inline(never)]
pub extern "C" fn record_exchange(item: &mut Item, value: u32) -> u64 {
    let previous = item.weight;
    item.weight = ((item.count as u64) << 32) | value as u64;
    item.count = previous as u32;
    previous ^ item.weight
}

#[inline(never)]
pub extern "C" fn pass_pair(x: u32, y: u32) -> u32 {
    affine(x, y).wrapping_add(y)
}

#[inline(never)]
pub extern "C" fn swap_pair(x: u32, y: u32) -> u32 {
    pass_pair(y, x).wrapping_sub(x)
}

#[inline(never)]
pub extern "C" fn chain_pair(x: u32, y: u32) -> u32 {
    swap_pair(x, y) ^ pass_pair(x, y)
}

#[inline(never)]
pub extern "C" fn select_pair(x: u32, y: u32) -> u32 {
    let a = if x & 8 == 0 { y } else { x };
    chain_pair(a, y ^ x).wrapping_add(x)
}

#[inline(never)]
pub extern "C" fn saved_pair(x: u32, y: u32) -> u32 {
    let saved = x.wrapping_sub(y);
    let a = swap_pair(x, y);
    let b = pass_pair(a, y);
    saved.wrapping_add(a ^ b)
}

#[inline(never)]
pub extern "C" fn joined_pair(x: u32, y: u32) -> u32 {
    let t = if x < y {
        saved_pair(y, x)
    } else {
        select_pair(x, y)
    };
    t.wrapping_add(y)
}

#[inline(never)]
pub extern "C" fn route_pair(x: u32, y: u32) -> u32 {
    let z = if x & 1 == 0 {
        joined_pair(y, x)
    } else {
        saved_pair(x, y)
    };
    z.wrapping_add(x ^ y)
}
#[inline(never)]
pub extern "C" fn cross_pair(x: u32, y: u32) -> u32 {
    let a = route_pair(x, y);
    let b = chain_pair(y, a);
    b.wrapping_sub(a ^ x)
}
#[inline(never)]
pub extern "C" fn fold_pair(x: u32, y: u32) -> u32 {
    let mut n = (x & 7) + 1;
    let mut a = y;
    while n != 0 {
        a = pass_pair(a, x ^ n);
        n = n.wrapping_sub(1);
    }
    a
}
#[inline(never)]
pub extern "C" fn branch_pair(x: u32, y: u32) -> u32 {
    let a = swap_pair(y, x);
    let b = if a < y { affine(a, x) } else { threshold(x, a) };
    b ^ y
}
#[inline(never)]
pub extern "C" fn relay_pair(x: u32, y: u32) -> u32 {
    let a = branch_pair(y, x);
    cross_pair(a, x ^ y).wrapping_add(a)
}
#[inline(never)]
pub extern "C" fn merge_pair(x: u32, y: u32) -> u32 {
    let a = if x < y {
        fold_pair(x, y)
    } else {
        select_pair(y, x)
    };
    affine(a, x).wrapping_sub(y)
}
#[inline(never)]
pub extern "C" fn guard_pair(x: u32, y: u32) -> u32 {
    if x == 0 {
        return y;
    }
    let t = merge_pair(y, x);
    if t == 0 {
        return x;
    }
    t ^ saved_pair(t, y)
}
#[inline(never)]
pub extern "C" fn deep_pair(x: u32, y: u32) -> u32 {
    let a = relay_pair(x, y);
    let b = guard_pair(y, a);
    a.wrapping_add(b) ^ x
}

type Callback = extern "C" fn(u32, u32) -> u32;

#[inline(never)]
pub extern "C" fn invoke_slot(f: Callback, x: u32, y: u32) -> u32 {
    f(y, x).wrapping_add(x)
}
#[inline(never)]
pub extern "C" fn select_slot(f: Callback, g: Callback, x: u32, y: u32) -> u32 {
    let chosen = if x < y { f } else { g };
    chosen(x, y) ^ x
}
#[inline(never)]
pub extern "C" fn repeat_slot(f: Callback, x: u32, y: u32) -> u32 {
    let mut i = (x & 7) + 1;
    let mut value = y;
    while i != 0 {
        value = f(value, i);
        i = i.wrapping_sub(1);
    }
    value
}
#[inline(never)]
pub extern "C" fn table_slot(table: &[Callback; 2], x: u32, y: u32) -> u32 {
    let f = if x & 1 == 0 { table[0] } else { table[1] };
    f(x, y).wrapping_sub(y)
}

#[inline(never)]
pub extern "C" fn bounded_sum(x: u32, y: u32) -> u32 {
    let mut n = y & 15;
    let mut acc = x;
    while n != 0 {
        acc = (acc ^ (acc >> 5)).wrapping_add(n);
        n = n.wrapping_sub(1);
    }
    acc
}
#[inline(never)]
pub extern "C" fn odd_steps(x: u32, y: u32) -> u32 {
    let mut n = x & 15;
    let mut acc = y;
    while n > 1 {
        acc = acc.wrapping_mul(3) ^ n;
        n = n.wrapping_sub(2);
    }
    acc
}
#[inline(never)]
pub extern "C" fn shared_left(x: u32, y: u32) -> u32 {
    let a = bounded_sum(y, x);
    a ^ pass_pair(x, a)
}
#[inline(never)]
pub extern "C" fn shared_right(x: u32, y: u32) -> u32 {
    let a = odd_steps(x, y);
    a.wrapping_add(pass_pair(a, y))
}
#[inline(never)]
pub extern "C" fn shared_join(x: u32, y: u32) -> u32 {
    let a = if x > y {
        shared_left(y, x)
    } else {
        shared_right(x, y)
    };
    a.wrapping_sub(x ^ y)
}
#[inline(never)]
pub extern "C" fn shared_fan(x: u32, y: u32) -> u32 {
    let a = shared_left(x, y);
    shared_right(y, a) ^ a
}
#[inline(never)]
pub extern "C" fn shared_loop(x: u32, y: u32) -> u32 {
    let a = shared_join(x, y);
    bounded_sum(a, y).wrapping_add(a)
}
#[inline(never)]
pub extern "C" fn shared_root(x: u32, y: u32) -> u32 {
    let a = shared_fan(x, y);
    let b = shared_loop(y, x);
    a ^ b
}
#[inline(never)]
pub extern "C" fn conditional_slot(f: Callback, x: u32, y: u32) -> u32 {
    if x == 0 { y } else { f(x, y).wrapping_add(x) }
}
#[inline(never)]
pub extern "C" fn saved_slot(f: Callback, x: u32, y: u32) -> u32 {
    let a = f(x, y);
    f(a, y) ^ x
}

#[inline(never)]
pub extern "C" fn guarded_join(x: u32, y: u32) -> u32 {
    if x == 0 || y > 31 {
        return y;
    }
    if x == y {
        return x.wrapping_add(1);
    }
    x ^ 31
}

#[inline(never)]
pub extern "C" fn carried_pair(x: u32, y: u32) -> u32 {
    let (mut a, mut b) = (x, y);
    let mut j = 0u32;
    while j < (y & 7) {
        (a, b) = (b.wrapping_add(3), a ^ j);
        j = j.wrapping_add(1);
    }
    a.wrapping_add(b)
}
