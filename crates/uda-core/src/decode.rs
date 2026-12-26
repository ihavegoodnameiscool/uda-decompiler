use super::Error;
use iced_x86::{Decoder, DecoderOptions, Formatter, IntelFormatter};
use serde::Serialize;
use yaxpeax_arch::{Arch, Decoder as ArmDecoder, U8Reader};
use yaxpeax_arm::armv8::a64::ARMv8;

pub const MAX_COUNT: usize = 4096;
#[derive(Debug, Serialize)]
pub struct Instruction {
    pub address: u64,
    pub bytes: Vec<u8>,
    pub text: String,
}
#[derive(Debug, Serialize, PartialEq, Eq)]
pub enum Stop {
    Limit,
    SectionEnd,
    InvalidOrTruncated,
}
#[derive(Debug, Serialize)]
pub struct Listing {
    pub instructions: Vec<Instruction>,
    pub stop: Stop,
    pub next_address: u64,
}

fn walk(
    mut bytes: &[u8],
    mut pc: u64,
    count: usize,
    mut decode: impl FnMut(&[u8], u64) -> Option<(usize, String)>,
) -> Result<Listing, Error> {
    let mut instructions = Vec::new();
    let stop = loop {
        if bytes.is_empty() {
            break Stop::SectionEnd;
        }
        if instructions.len() == count {
            break Stop::Limit;
        }
        let Some((len, text)) = decode(bytes, pc) else {
            break Stop::InvalidOrTruncated;
        };
        let (raw, rest) = bytes.split_at(len);
        instructions.push(Instruction {
            address: pc,
            bytes: raw.to_vec(),
            text,
        });
        pc = pc.checked_add(len as u64).ok_or(Error::Overflow)?;
        bytes = rest;
    };
    Ok(Listing {
        instructions,
        stop,
        next_address: pc,
    })
}
pub(super) fn x86(bytes: &[u8], pc: u64, count: usize) -> Result<Listing, Error> {
    x86_mode(bytes, pc, count, 64)
}
pub(super) fn x86_mode(bytes: &[u8], pc: u64, count: usize, bits: u32) -> Result<Listing, Error> {
    let mut formatter = IntelFormatter::new();
    walk(bytes, pc, count, |data, address| {
        let mut decoder = Decoder::with_ip(bits, data, address, DecoderOptions::NONE);
        let instruction = decoder.decode();
        if instruction.is_invalid() {
            return None;
        }
        let mut text = String::new();
        formatter.format(&instruction, &mut text);
        Some((instruction.len(), text))
    })
}
pub(super) fn arm(bytes: &[u8], pc: u64, count: usize) -> Result<Listing, Error> {
    if !pc.is_multiple_of(4) {
        return Err(Error::Alignment);
    }
    let decoder = <ARMv8 as Arch>::Decoder::default();
    walk(bytes, pc, count, |data, _| {
        let mut reader = U8Reader::new(data.get(..4)?);
        let instruction = decoder.decode(&mut reader).ok()?;
        Some((4, instruction.to_string()))
    })
}

/// Thumb VFP encodings absent from the ARMv7 decoder. Preserve exact
/// bytes for unsupported operations and expose the memory-transfer subset.
pub fn thumb_vfp(data: &[u8]) -> Option<(u16, u16)> {
    let a = u16::from_le_bytes(data.get(..2)?.try_into().ok()?);
    let b = u16::from_le_bytes(data.get(2..4)?.try_into().ok()?);
    ((0xec00..0xef00).contains(&a) && b & 0xe00 == 0xa00).then_some((a, b))
}
pub(super) fn arm32(bytes: &[u8], pc: u64, count: usize, thumb: bool) -> Result<Listing, Error> {
    if !pc.is_multiple_of(if thumb { 2 } else { 4 }) {
        return Err(Error::Alignment);
    }
    let decoder = yaxpeax_arm::armv7::InstDecoder::default().with_thumb_mode(thumb);
    walk(bytes, pc, count, |data, _| {
        if thumb && let Some((a, b)) = thumb_vfp(data) {
            return Some((4, format!(".inst.w 0x{a:04x}{b:04x}")));
        }
        let i = decoder.decode(&mut U8Reader::new(data)).ok()?;
        Some((if thumb && !i.wide() { 2 } else { 4 }, i.to_string()))
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn variable_length_and_resume() {
        let code = [0x48, 0x89, 0xe5, 0xc3];
        let listing = x86(&code, 0x1000, 1).unwrap();
        assert_eq!(listing.stop, Stop::Limit);
        assert_eq!(listing.next_address, 0x1003);
        assert_eq!(listing.instructions[0].bytes, code[..3]);
        assert_eq!(x86(&code, 0x1000, 4).unwrap().instructions[1].text, "ret");
    }
    #[test]
    fn arm_boundaries() {
        let code = [0xc0, 0x03, 0x5f, 0xd6, 0];
        assert!(matches!(arm(&code, 1, 1), Err(Error::Alignment)));
        let listing = arm(&code, 4, 2).unwrap();
        assert_eq!(listing.instructions[0].text, "ret");
        assert_eq!(listing.stop, Stop::InvalidOrTruncated);
        assert_eq!(listing.next_address, 8);
    }
    #[test]
    fn truncated_and_overflow() {
        assert_eq!(x86(&[0x0f], 0, 1).unwrap().stop, Stop::InvalidOrTruncated);
        assert!(matches!(x86(&[0x90], u64::MAX, 1), Err(Error::Overflow)));
    }
}
