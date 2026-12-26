//! Printable runs in file-backed data. No terminator is required.
use super::*;
#[derive(Debug, Serialize)]
pub struct StringLiteral {
    pub address: u64,
    pub text: String,
    pub wide: bool,
}
impl StringLiteral {
    pub fn contains(&self, address: u64) -> bool {
        let bytes = if !self.wide {
            self.text.len()
        } else if self.text.is_ascii() {
            self.text.len() * 2
        } else {
            self.text.encode_utf16().count() * 2
        };
        address
            .checked_sub(self.address)
            .is_some_and(|n| n < bytes as u64)
    }
}
fn scan(data: &[u8], base: u64, out: &mut Vec<StringLiteral>) {
    let printable = |b: u8| b.is_ascii_graphic() || b == b' ';
    let mut i = 0;
    while i < data.len() {
        if !printable(data[i]) {
            i += 1;
            continue;
        }
        let start = i;
        let wide = data.get(i + 1) == Some(&0);
        let step = if wide { 2 } else { 1 };
        while i < data.len() && printable(data[i]) && (!wide || data.get(i + 1) == Some(&0)) {
            i += step;
        }
        if (i - start) / step >= 4
            && let Some(address) = base.checked_add(start as u64)
        {
            let text: String = data[start..i]
                .iter()
                .step_by(step)
                .map(|&b| b as char)
                .collect();
            if !text.trim().is_empty() {
                out.push(StringLiteral {
                    address,
                    text,
                    wide,
                });
            }
        }
    }
}
impl Image<'_> {
    pub fn strings(&self) -> Vec<StringLiteral> {
        let mut out = Vec::new();
        for section in self.file.sections() {
            if !matches!(
                section.kind(),
                SectionKind::Data
                    | SectionKind::ReadOnlyData
                    | SectionKind::ReadOnlyString
                    | SectionKind::OtherString
                    | SectionKind::Tls
            ) {
                continue;
            }
            if let Ok(data) = section.data() {
                scan(
                    &data[..data.len().min(section.size() as usize)],
                    section.address(),
                    &mut out,
                );
            }
        }
        out.sort_by_key(|s| s.address);
        out
    }
}
#[test]
fn runs_have_exact_byte_ranges() {
    let mut out = vec![];
    scan(b"hi\0Hello\0A\0B\0C\0D\0\0\0end!", 0x1000, &mut out);
    assert_eq!(
        out.iter()
            .map(|s| (s.address, s.text.as_str()))
            .collect::<Vec<_>>(),
        [(0x1003, "Hello"), (0x1009, "ABCD"), (0x1013, "end!")]
    );
    assert!(out[1].wide && out[1].contains(0x1010) && !out[1].contains(0x1011));
}

impl StringLiteral {
    /// Quote the text as one pseudocode token, including embedded escapes.
    pub fn quoted(&self) -> String {
        let prefix = if self.wide { "u" } else { "" };
        format!("{prefix}{:?}", self.text)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Encoding {
    Narrow,
    Wide,
    Detect,
}

// Call arguments can point into a merged literal, and the printable-runs
// browser deliberately splits at newlines. Decode from the actual pointer.
fn terminated(bytes: &[u8], address: u64, encoding: Encoding) -> Option<StringLiteral> {
    let bytes = &bytes[..bytes.len().min(4096)];
    let valid = |s: &str| {
        !s.is_empty()
            && (encoding != Encoding::Detect || !s.trim().is_empty())
            && s.chars()
                .all(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'))
    };
    // Require evidence for wide strings outside a dedicated UTF-16 section.
    let wide = encoding == Encoding::Wide
        || (encoding == Encoding::Detect && matches!(bytes, [1..=127, 0, 1..=127, 0, ..]));
    let text = if wide {
        if !address.is_multiple_of(2) {
            return None;
        }
        let words = || {
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
        };
        let end = words().position(|w| w == 0)?;
        if encoding == Encoding::Detect && end < 3 {
            return None;
        }
        char::decode_utf16(words().take(end))
            .collect::<Result<String, _>>()
            .ok()?
    } else {
        let end = bytes.iter().position(|&b| b == 0)?;
        let s = std::str::from_utf8(&bytes[..end]).ok()?;
        if encoding == Encoding::Detect && s.chars().nth(1).is_none() {
            return None;
        }
        s.to_owned()
    };
    valid(&text).then_some(StringLiteral {
        address,
        text,
        wide,
    })
}

impl Image<'_> {
    /// Read one bounded, terminated string from immutable file data. Do not
    /// scan the full image or treat mutable buffers as constant literals.
    pub fn string_at(&self, address: u64) -> Option<StringLiteral> {
        if address == 0 {
            return None;
        }
        let mut sections = self.file.sections().filter(|s| {
            address
                .checked_sub(s.address())
                .is_some_and(|off| off < s.size())
                && s.file_range().is_some()
                && s.kind() != SectionKind::Debug
        });
        let s = sections.next()?;
        if sections.next().is_some() {
            return None;
        }
        let encoding = match (s.segment_name().ok().flatten(), s.name().ok(), s.kind()) {
            (Some("__TEXT"), Some("__ustring"), _) => Encoding::Wide,
            (Some("__TEXT"), Some("__cstring"), _) => Encoding::Narrow,
            (_, _, SectionKind::ReadOnlyString | SectionKind::ReadOnlyData) => Encoding::Detect,
            _ => return None,
        };
        let offset = usize::try_from(address - s.address()).ok()?;
        let data = s.data().ok()?;
        let bytes = data.get(offset..data.len().min(s.size() as usize))?;
        terminated(bytes, address, encoding)
    }
}

#[test]
fn exact_strings_are_bounded_and_escaped() {
    assert_eq!(
        terminated(b"a\0b\0c\0\0", 0x1000, Encoding::Narrow)
            .unwrap()
            .text,
        "a"
    );
    let narrow = terminated(b"say \"hi\"\\test\n\0other", 0x1000, Encoding::Detect).unwrap();
    assert_eq!(narrow.quoted(), r#""say \"hi\"\\test\n""#);
    let wide = terminated(b"U\0D\0A\0\0\0", 0x1000, Encoding::Detect).unwrap();
    assert_eq!(wide.quoted(), r#"u"UDA""#);
    assert!(terminated(b"U\0D\0A\0\0\0", 0x1001, Encoding::Detect).is_none());
    assert!(terminated(b"unterminated", 0x1000, Encoding::Detect).is_none());
    assert!(terminated(b"binary\x01\0", 0x1000, Encoding::Detect).is_none());
    assert!(terminated(&[b'a'; 4097], 0x1000, Encoding::Detect).is_none());
    assert!(terminated(&[0, 0xd8, 0, 0], 0x1000, Encoding::Wide).is_none());
}
