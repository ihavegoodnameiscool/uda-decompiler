//! Known-source input for the desktop navigation test.
#[inline(never)]
pub extern "C" fn greeting() -> *const u8 {
    b"Welcome to UDA!\0".as_ptr()
}

#[inline(never)]
pub extern "C" fn select_message(enabled: u32) -> *const u8 {
    if enabled == 0 {
        b"No message\0".as_ptr()
    } else {
        greeting()
    }
}

#[inline(never)]
pub extern "C" fn increment(n: u32) -> u32 {
    n.wrapping_add(1)
}

#[inline(never)]
pub extern "C" fn twice(n: u32) -> u32 {
    increment(n).wrapping_mul(2)
}

// Retain both integer argument registers in the optimized, linked fixture.
#[inline(never)]
pub extern "C" fn format_message(level: u32, format: *const u8) -> usize {
    (format as usize).wrapping_add(level as usize)
}

#[inline(never)]
pub extern "C" fn report_identity() -> usize {
    format_message(0, b"Current identity is %d\0".as_ptr()).wrapping_add(1)
}

#[repr(C)]
pub struct ConfigRecord {
    pub flags: u32,
    pub count: u32,
    pub total: u64,
}

#[inline(never)]
pub extern "C" fn config_total(p: &ConfigRecord) -> u64 {
    p.total.wrapping_add(u64::from(p.count))
}
#[inline(never)]
pub extern "C" fn parse_config(p: &ConfigRecord) -> u64 {
    config_total(p).wrapping_add(1)
}

#[inline(never)]
pub extern "C" fn mode_value(mode: u32) -> u32 {
    if mode == 7 { 123 } else { 321 }
}
#[inline(never)]
pub extern "C" fn read_indirect(pointer: &&u32) -> u32 {
    **pointer
}
