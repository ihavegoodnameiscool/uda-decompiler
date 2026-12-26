//! Local, rebased pointers in immutable Mach-O tables. Decode actual
//! chain members only. Never mask arbitrary words into code addresses.
use super::*;
use std::collections::BTreeMap;
#[derive(Default)]
pub(super) struct Slots {
    local: BTreeMap<u64, u64>,
    types: BTreeMap<u64, ClassInfoKind>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClassInfoKind {
    Root,
    Single,
    Multiple,
}

// Only accept a bind to the address point of a known ABI type descriptor.
// Local rebases and external binds must never share the pointer lookup.
fn descriptor(blob: &[u8], raw: u64) -> Option<ClassInfoKind> {
    if u32at(blob, 24)? != 0 || (raw >> 32) & 0x7ffff != 0 {
        return None;
    }
    let ordinal = (raw & 0xffffff) as usize;
    if ordinal >= u32at(blob, 16)? {
        return None;
    }
    let format = u32at(blob, 20)?;
    let size = match format {
        1 => 4,
        2 => 8,
        3 => 16,
        _ => return None,
    };
    let pos = u32at(blob, 8)?.checked_add(ordinal.checked_mul(size)?)?;
    let (off, extra) = match format {
        1 => (u32at(blob, pos)? >> 9, 0),
        2 => (
            u32at(blob, pos)? >> 9,
            i32::from_le_bytes(word(blob, pos + 4)?) as i64,
        ),
        _ => (
            u32at(blob, pos + 4)?,
            i64::from_le_bytes(word(blob, pos + 8)?),
        ),
    };
    if extra.checked_add(((raw >> 24) & 255) as i64)? != 16 {
        return None;
    }
    let rest = blob.get(u32at(blob, 12)?.checked_add(off)?..)?;
    descriptor_name(rest.get(..rest.iter().take(64).position(|b| *b == 0)?)?)
}
fn descriptor_name(name: &[u8]) -> Option<ClassInfoKind> {
    match name {
        b"__ZTVN10__cxxabiv117__class_type_infoE" => Some(ClassInfoKind::Root),
        b"__ZTVN10__cxxabiv120__si_class_type_infoE" => Some(ClassInfoKind::Single),
        b"__ZTVN10__cxxabiv121__vmi_class_type_infoE" => Some(ClassInfoKind::Multiple),
        _ => None,
    }
}

fn word<const N: usize>(data: &[u8], at: usize) -> Option<[u8; N]> {
    data.get(at..at.checked_add(N)?)?.try_into().ok()
}
fn u32at(b: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_le_bytes(word(b, i)?) as usize)
}
fn u16at(b: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_le_bytes(word(b, i)?) as usize)
}

impl Image<'_> {
    pub fn table_pointer(&self, slot: u64) -> Option<u64> {
        self.dispatch
            .get_or_init(|| self.rebased_slots().unwrap_or_default())
            .local
            .get(&slot)
            .copied()
    }
    pub fn class_descriptors(&self) -> &BTreeMap<u64, ClassInfoKind> {
        &self
            .dispatch
            .get_or_init(|| self.rebased_slots().unwrap_or_default())
            .types
    }
    pub fn class_tables(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        let slots = self
            .dispatch
            .get_or_init(|| self.rebased_slots().unwrap_or_default());
        slots.local.iter().filter_map(|(&slot, &target)| {
            (slots.types.contains_key(&target)).then_some((slot.checked_add(8)?, target))
        })
    }
    /// Only file-backed Mach-O C++ metadata and its read-only type names.
    pub fn class_data(&self, address: u64) -> Option<&[u8]> {
        self.file.sections().find_map(|s| {
            if !matches!(
                (s.segment_name().ok()??, s.name().ok()?),
                ("__DATA_CONST", "__const") | ("__TEXT", "__const" | "__cstring")
            ) {
                return None;
            }
            let off = usize::try_from(address.checked_sub(s.address())?).ok()?;
            if off as u64 >= s.size() {
                return None;
            }
            s.data().ok()?.get(off..)
        })
    }
    fn rebased_slots(&self) -> Option<Slots> {
        let object::File::MachO64(file) = &self.file else {
            return None;
        };
        if !file.is_little_endian() {
            return None;
        }
        let base = file
            .segments()
            .find(|s| s.name().ok().flatten() == Some("__TEXT"))?
            .address();
        let mut commands = file.macho_load_commands().ok()?;
        let mut blob = None;
        let mut legacy = None;
        let mut binds = None;
        while let Some(cmd) = commands.next().ok()? {
            if matches!(
                cmd.cmd(),
                object::macho::LC_DYLD_INFO_ONLY | object::macho::LC_DYLD_INFO
            ) {
                let data: &object::macho::DyldInfoCommand<object::Endianness> = cmd.data().ok()?;
                let off = data.rebase_off.get(file.endian()) as usize;
                let size = data.rebase_size.get(file.endian()) as usize;
                if size > 0 {
                    if legacy.is_some() || size > 8_388_608 {
                        return None;
                    }
                    legacy = Some(file.data().get(off..off.checked_add(size)?)?);
                    let start = data.bind_off.get(file.endian()) as usize;
                    let len = data.bind_size.get(file.endian()) as usize;
                    if len <= 8_388_608 {
                        binds = file.data().get(start..start.checked_add(len)?);
                    }
                }
            }
            if cmd.cmd() != object::macho::LC_DYLD_CHAINED_FIXUPS {
                continue;
            }
            if blob.is_some() {
                return None;
            }
            let data: &object::macho::LinkeditDataCommand<object::Endianness> = cmd.data().ok()?;
            let offset = data.dataoff.get(file.endian()) as usize;
            blob = Some(
                file.data()
                    .get(offset..offset.checked_add(data.datasize.get(file.endian()) as usize)?)?,
            );
        }
        if let Some(bytes) = legacy {
            if blob.is_some() {
                return None;
            }
            let mut slots = Slots::default();
            let segments: Vec<_> = file.segments().take(16).collect();
            rebases(bytes, |idx, off| {
                let seg = segments.get(idx)?;
                if off.checked_add(8)? > seg.size() as usize {
                    return None;
                }
                if seg.name().ok().flatten() == Some("__DATA_CONST") && off.is_multiple_of(8) {
                    let addr = seg.address().checked_add(off as u64)?;
                    slots
                        .local
                        .insert(addr, u64::from_le_bytes(word(seg.data().ok()?, off)?));
                }
                Some(())
            })?;
            if let Some(bytes) = binds {
                let ranges = segments
                    .iter()
                    .map(|s| {
                        (s.name().ok().flatten() == Some("__DATA_CONST"))
                            .then_some((s.address(), s.size()))
                    })
                    .collect::<Vec<_>>();
                slots.types = classic_types(bytes, &ranges).unwrap_or_default();
            }
            return self.immutable(slots);
        }
        let blob = blob?;
        if u32at(blob, 0)? != 0 {
            return None;
        }
        let starts = blob.get(u32at(blob, 4)?..)?;
        let count = u32at(starts, 0)?;
        if count > 1024 || count != file.segments().count() {
            return None;
        }
        let mut slots = Slots::default();
        let mut fuel = 1_000_000usize;
        for (idx, seg) in file.segments().enumerate() {
            if seg.name().ok().flatten() != Some("__DATA_CONST") {
                continue;
            }
            let offset = u32at(starts, 4 + 4 * idx)?;
            if offset == 0 {
                continue;
            }
            let desc = starts.get(offset..offset.checked_add(u32at(starts, offset)?)?)?;
            let page = u16at(desc, 4)?;
            let kind = u16at(desc, 6)?;
            if !matches!(kind, 2 | 6)
                || !matches!(page, 4096 | 16384)
                || base.checked_add(u64::from_le_bytes(word(desc, 8)?))? != seg.address()
            {
                return None;
            }
            let data = seg.data().ok()?;
            for n in 0..u16at(desc, 20)? {
                let mut within = u16at(desc, 22 + 2 * n)?;
                if within == 0xffff {
                    continue;
                }
                loop {
                    fuel = fuel.checked_sub(1)?;
                    if within + 8 > page || !within.is_multiple_of(4) {
                        return None;
                    }
                    let off = n * page + within;
                    let raw = u64::from_le_bytes(word(data, off)?);
                    let slot = seg.address().checked_add(off as u64)?;
                    // Skip imports, high-byte tags and reserved bits.
                    if raw >> 63 == 0 && (raw >> 36) & 0x7fff == 0 && slot.is_multiple_of(8) {
                        let target = raw & 0xf_ffff_ffff;
                        let addr = if kind == 6 {
                            base.checked_add(target)?
                        } else {
                            target
                        };
                        slots.local.insert(slot, addr);
                    }
                    if raw >> 63 != 0
                        && slot.is_multiple_of(8)
                        && let Some(kind) = descriptor(blob, raw)
                    {
                        slots.types.insert(slot, kind);
                    }
                    let next = ((raw >> 51) & 0xfff) as usize;
                    if next == 0 {
                        break;
                    }
                    if next < 2 {
                        return None;
                    }
                    within += 4 * next;
                }
            }
        }
        self.immutable(slots)
    }

    fn immutable(&self, mut slots: Slots) -> Option<Slots> {
        // Do not treat GOT entries or Objective-C runtime metadata as
        // immutable C++ objects.
        let mut ranges = Vec::new();
        for s in self.file.sections() {
            if s.segment_name().ok().flatten() == Some("__DATA_CONST")
                && s.name().ok() == Some("__const")
            {
                ranges.push(s.address()..s.address().checked_add(s.size())?);
                if ranges.len() > 16 {
                    return None;
                }
            }
        }
        slots
            .local
            .retain(|&k, _| ranges.iter().any(|r| r.contains(&k) && r.end - k >= 8));
        slots
            .types
            .retain(|&k, _| ranges.iter().any(|r| r.contains(&k) && r.end - k >= 16));
        Some(slots)
    }
}

fn uleb(bytes: &mut &[u8]) -> Option<usize> {
    let mut n = 0u64;
    for shift in (0..64).step_by(7) {
        let (&b, rest) = bytes.split_first()?;
        *bytes = rest;
        if shift == 63 && b > 1 {
            return None;
        }
        n |= u64::from(b & 127) << shift;
        if b < 128 {
            return usize::try_from(n).ok();
        }
    }
    None
}
// Decode the ordinary dyld bind stream only. Unsupported or malformed
// operations drop the descriptor index without affecting local rebases.
fn classic_types(
    mut bytes: &[u8],
    segments: &[Option<(u64, u64)>],
) -> Option<BTreeMap<u64, ClassInfoKind>> {
    use object::macho::*;
    let mut output = BTreeMap::new();
    let mut segment = None;
    let mut off = 0usize;
    let mut pointer = true;
    let mut symbol = None;
    let mut at_address_point = false;
    let mut fuel = 1_000_000usize;
    while let Some((&op, rest)) = bytes.split_first() {
        bytes = rest;
        let imm = usize::from(op & 15);
        let (count, skip) = match op & BIND_OPCODE_MASK {
            BIND_OPCODE_DONE => return (op == 0).then_some(output),
            BIND_OPCODE_SET_DYLIB_ORDINAL_IMM | BIND_OPCODE_SET_DYLIB_SPECIAL_IMM => continue,
            BIND_OPCODE_SET_DYLIB_ORDINAL_ULEB => {
                uleb(&mut bytes)?;
                continue;
            }
            BIND_OPCODE_SET_SYMBOL_TRAILING_FLAGS_IMM => {
                let n = bytes.iter().position(|&b| b == 0)?;
                symbol = descriptor_name(&bytes[..n]);
                bytes = &bytes[n + 1..];
                continue;
            }
            BIND_OPCODE_SET_TYPE_IMM => {
                pointer = imm == 1;
                continue;
            }
            BIND_OPCODE_SET_ADDEND_SLEB => {
                // The only supported addend is +16. Consume any other SLEB
                // without accidentally interpreting a negative value as +16.
                let n = bytes.iter().take(10).position(|b| b & 128 == 0)?;
                at_address_point = n == 0 && bytes[0] == 16;
                bytes = &bytes[n + 1..];
                continue;
            }
            BIND_OPCODE_SET_SEGMENT_AND_OFFSET_ULEB => {
                segment = Some(imm);
                off = uleb(&mut bytes)?;
                continue;
            }
            BIND_OPCODE_ADD_ADDR_ULEB => {
                // ld64 can move back to an earlier slot with a two's
                // complement delta encoded as a full-width ULEB.
                off = off.checked_add_signed(uleb(&mut bytes)? as isize)?;
                continue;
            }
            BIND_OPCODE_DO_BIND => (1, 0),
            BIND_OPCODE_DO_BIND_ADD_ADDR_ULEB => (1, uleb(&mut bytes)?),
            BIND_OPCODE_DO_BIND_ADD_ADDR_IMM_SCALED => (1, imm * 8),
            BIND_OPCODE_DO_BIND_ULEB_TIMES_SKIPPING_ULEB => (uleb(&mut bytes)?, uleb(&mut bytes)?),
            _ => return None,
        };
        fuel = fuel.checked_sub(count)?;
        let range = segments.get(segment?)?;
        for _ in 0..count {
            if let (Some((start, size)), Some(kind)) = (range, symbol)
                && pointer
                && at_address_point
                && off.is_multiple_of(8)
                && off.checked_add(8)? as u64 <= *size
            {
                output.insert(start.checked_add(off as u64)?, kind);
            }
            off = off.checked_add(8)?.checked_add_signed(skip as isize)?;
        }
    }
    Some(output)
}

// Classic LC_DYLD_INFO rebase bytecode. Only pointer relocations
// describe table slots. Reject incomplete streams and unsupported types.
fn rebases(mut bytes: &[u8], mut emit: impl FnMut(usize, usize) -> Option<()>) -> Option<()> {
    use object::macho::*;
    // Apple's linker can end exactly at the declared, pointer-aligned
    // stream boundary without padding (and therefore without a DONE byte).
    let aligned = bytes.len().is_multiple_of(8);
    let mut segment = None;
    let mut off = 0usize;
    let mut pointer = false;
    let mut fuel = 1_000_000usize;
    while let Some((&op, rest)) = bytes.split_first() {
        bytes = rest;
        let imm = usize::from(op & 15);
        let (count, skip) = match op & REBASE_OPCODE_MASK {
            REBASE_OPCODE_DONE => return (op == 0).then_some(()),
            REBASE_OPCODE_SET_TYPE_IMM => {
                pointer = imm == 1;
                continue;
            }
            REBASE_OPCODE_SET_SEGMENT_AND_OFFSET_ULEB => {
                segment = Some(imm);
                off = uleb(&mut bytes)?;
                continue;
            }
            REBASE_OPCODE_ADD_ADDR_ULEB => {
                off = off.checked_add(uleb(&mut bytes)?)?;
                continue;
            }
            REBASE_OPCODE_ADD_ADDR_IMM_SCALED => {
                off = off.checked_add(8 * imm)?;
                continue;
            }
            REBASE_OPCODE_DO_REBASE_IMM_TIMES => (imm, 0),
            REBASE_OPCODE_DO_REBASE_ULEB_TIMES => (uleb(&mut bytes)?, 0),
            REBASE_OPCODE_DO_REBASE_ADD_ADDR_ULEB => (1, uleb(&mut bytes)?),
            REBASE_OPCODE_DO_REBASE_ULEB_TIMES_SKIPPING_ULEB => {
                (uleb(&mut bytes)?, uleb(&mut bytes)?)
            }
            _ => return None,
        };
        if !pointer {
            return None;
        }
        fuel = fuel.checked_sub(count)?;
        for _ in 0..count {
            emit(segment?, off)?;
            off = off.checked_add(8)?.checked_add(skip)?;
        }
        if aligned && bytes.is_empty() && count != 0 {
            return Some(());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classic_stream_checks_bounds_and_stride() {
        let mut slots = Vec::new();
        rebases(&[0x11, 0x22, 8, 0x52, 0x80, 2, 8, 0], |idx, off| {
            slots.push((idx, off));
            Some(())
        })
        .unwrap();
        assert_eq!(slots, [(2, 8), (2, 16), (2, 24), (2, 40)]);
        slots.clear();
        rebases(
            &[0x11, 0x21, 0x10, 0x52, 0x42, 0x70, 0x10, 0x51],
            |idx, off| {
                slots.push((idx, off));
                Some(())
            },
        )
        .unwrap();
        assert_eq!(slots, [(1, 16), (1, 24), (1, 48), (1, 72)]);
        for bad in [
            &[0x11, 0x21, 0x10, 0x52, 0x42, 0x70, 0x10, 0x60][..],
            &[0x11, 0x22, 0x80][..],
            &[0x11, 0x52, 0],
            &[0x12, 0x22, 0, 0x51, 0],
            &[0x11, 0x22, 0, 0x60, 0xff, 0xff, 0x7f, 0],
            &[0x11, 0x22, 0, 0x51],
        ] {
            assert!(rebases(bad, |_, _| Some(())).is_none());
        }
    }
}
