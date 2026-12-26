//! Local, deterministic input for the decompiler. Build with opt-level=2.
use std::hint::black_box;

#[inline(never)]
pub extern "C" fn adjust(amount: i32, discount: i32) -> i32 {
    if amount > 100 {
        amount.wrapping_sub(discount)
    } else {
        amount.wrapping_add(2)
    }
}

#[inline(never)]
pub extern "C" fn invoice(amount: i32, discount: i32) -> i32 {
    let first = adjust(amount, discount);
    let second = adjust(amount.wrapping_add(10), discount);
    first.wrapping_add(second)
}

#[inline(never)]
pub extern "C" fn total(count: u32, discount: i32) -> i32 {
    let mut result = 0i32;
    for i in 0..count {
        result = result.wrapping_add(invoice(i as i32, discount));
    }
    result
}

#[inline(never)]
pub extern "C" fn apply(f: extern "C" fn(i32, i32) -> i32, a: i32, b: i32) -> i32 {
    f(a, b).wrapping_add(1)
}

fn main() {
    black_box(total(black_box(5), black_box(7)));
    black_box(apply(black_box(adjust), 12, 45));
}
