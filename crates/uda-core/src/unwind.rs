//! Linker unwind coverage in stripped ELF images. No debug information or
//! unwind bytecode evaluation is needed to read an FDE's address interval.
use super::*;
use gimli::{BaseAddresses, CieOrFde, EhFrame, LittleEndian, UnwindSection};

impl Image<'_> {
    /// Return non-overlapping ranges wholly contained in the main code
    /// section. An FDE can describe only a fragment of a logical function.
    pub fn unwind_ranges(&self) -> Vec<(u64, u64)> {
        if self.file.format() != BinaryFormat::Elf
            || self.file.architecture() != Architecture::X86_64
            || !self.file.is_little_endian()
        {
            return vec![];
        }
        let (Some(text), Some(section)) = (
            self.file.section_by_name(".text"),
            self.file.section_by_name(".eh_frame"),
        ) else {
            return vec![];
        };
        let Ok(data) = section.data() else {
            return vec![];
        };
        if text.kind() != SectionKind::Text || data.len() > 128 * 1024 * 1024 {
            return vec![];
        }
        ranges(data, section.address(), text.address(), text.size())
    }
}
fn ranges(data: &[u8], base: u64, text: u64, size: u64) -> Vec<(u64, u64)> {
    let bases = BaseAddresses::default().set_eh_frame(base).set_text(text);
    let mut section = EhFrame::new(data, LittleEndian);
    section.set_address_size(8);
    let mut entries = section.entries(&bases);
    let mut ranges = vec![];
    while let Ok(Some(entry)) = entries.next() {
        let CieOrFde::Fde(partial) = entry else {
            continue;
        };
        let Ok(fde) = partial.parse(EhFrame::cie_from_offset) else {
            continue;
        };
        let (start, len) = (fde.initial_address(), fde.len());
        if len != 0
            && start.checked_add(len).is_some()
            && start
                .checked_sub(text)
                .and_then(|d| d.checked_add(len))
                .is_some_and(|end| end <= size)
        {
            ranges.push((start, len));
            if ranges.len() > 1_000_000 {
                return vec![];
            }
        }
    }
    ranges.sort_unstable();
    ranges.dedup();
    let mut end = 0;
    let mut valid = vec![];
    for (i, &(a, n)) in ranges.iter().enumerate() {
        if a >= end && ranges.get(i + 1).is_none_or(|&(next, _)| next >= a + n) {
            valid.push((a, n))
        }
        end = end.max(a + n);
    }
    valid
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn relative_fde_must_fit_text() {
        // zR augmentation, signed 32-bit PC-relative start.
        let bytes = [
            16, 0, 0, 0, 0, 0, 0, 0, 1, b'z', b'R', 0, 1, 0x78, 16, 1, 0x1b, 0, 0, 0, 16, 0, 0, 0,
            24, 0, 0, 0, 0xe4, 0x0f, 0, 0, 32, 0, 0, 0, 0, 0, 0, 0,
        ];
        assert_eq!(ranges(&bytes, 0x1000, 0x2000, 32), [(0x2000, 32)]);
        assert!(ranges(&bytes, 0x1000, 0x2000, 31).is_empty());
        for end in 0..bytes.len() {
            assert!(ranges(&bytes[..end], 0x1000, 0x2000, 32).is_empty());
        }
    }
}
