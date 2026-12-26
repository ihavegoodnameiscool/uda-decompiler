//! Read-only analysis of a single linked image. All addresses are unslid VAs.
mod dispatch;
mod unwind;
pub use dispatch::ClassInfoKind;
mod imports;
pub use imports::Import;
mod decode;
mod strings;
pub use decode::{Instruction, Listing, MAX_COUNT, Stop, thumb_vfp};
use object::{
    Architecture, BinaryFormat, Object, ObjectKind, ObjectSection, ObjectSegment, ObjectSymbol,
    SectionKind,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
pub use strings::StringLiteral;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("cannot read binary: {0}")]
    Parse(#[from] object::Error),
    #[error("expected a linked ELF, PE or thin Mach-O executable or library")]
    UnsupportedImage,
    #[error("decoding requires little-endian x86, x86-64, ARM or ARM64")]
    UnsupportedCpu,
    #[error("no entry point available, supply a virtual address")]
    NoEntry,
    #[error("{0:#x} is outside file-backed code")]
    Unmapped(u64),
    #[error("overlapping code sections at {0:#x}")]
    Ambiguous(u64),
    #[error("instruction address is misaligned for the selected ARM mode")]
    Alignment,
    #[error("instruction count must be in 1..={MAX_COUNT}")]
    Count,
    #[error("address overflow")]
    Overflow,
}

#[derive(Debug, Serialize)]
pub struct Info {
    pub sha256: String,
    pub size: u64,
    pub format: String,
    pub architecture: String,
    pub little_endian: bool,
    pub entry: Option<u64>,
    pub sections: Vec<Section>,
}
#[derive(Debug, Serialize)]
pub struct Section {
    pub name: String,
    pub address: u64,
    pub size: u64,
    pub file_offset: Option<u64>,
    pub file_size: u64,
    pub code: bool,
}
#[derive(Debug, Serialize, Eq, PartialEq, Ord, PartialOrd)]
pub struct Symbol {
    pub address: u64,
    pub name: String,
    pub size: u64,
}

pub struct Image<'a> {
    file: object::File<'a>,
    info: Info,
    dispatch: std::sync::OnceLock<dispatch::Slots>,
}

impl<'a> Image<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        let file = object::File::parse(bytes)?;
        if !matches!(file.kind(), ObjectKind::Executable | ObjectKind::Dynamic)
            || !matches!(
                file.format(),
                BinaryFormat::Elf | BinaryFormat::MachO | BinaryFormat::Pe
            )
        {
            return Err(Error::UnsupportedImage);
        }
        let sections: Vec<_> = file
            .sections()
            .map(|s| {
                let range = s.file_range();
                Ok(Section {
                    name: String::from_utf8_lossy(s.name_bytes()?).into_owned(),
                    address: s.address(),
                    size: s.size(),
                    file_offset: range.map(|r| r.0),
                    file_size: range.map_or(0, |r| r.1),
                    code: s.kind() == SectionKind::Text,
                })
            })
            .collect::<Result<_, object::Error>>()?;
        let entry = entry_address(&file, &sections)?;
        let info = Info {
            sha256: format!("{:x}", Sha256::digest(bytes)),
            size: bytes.len() as u64,
            format: format!("{:?}", file.format()),
            architecture: format!("{:?}", file.architecture()),
            little_endian: file.is_little_endian(),
            entry,
            sections,
        };
        Ok(Self {
            file,
            info,
            dispatch: Default::default(),
        })
    }
    pub fn info(&self) -> &Info {
        &self.info
    }

    /// Named definitions from the ordinary and dynamic symbol tables.
    pub fn symbols(&self) -> Vec<Symbol> {
        self.definitions(false)
    }

    /// Read an on-disk 64-bit slot in a recognized linkage table. No loader
    /// relocations or runtime rebinding have been applied.
    pub fn linked_pointer(&self, address: u64) -> Option<u64> {
        self.file.sections().find_map(|s| {
            let off = usize::try_from(address.checked_sub(s.address())?).ok()?;
            if off as u64 >= s.size()
                || !matches!(
                    s.name().ok()?,
                    ".got" | ".got.plt" | "__got" | "__la_symbol_ptr" | "__nl_symbol_ptr"
                )
            {
                return None;
            }
            let bytes = s.data().ok()?.get(off..off.checked_add(8)?)?;
            Some(u64::from_le_bytes(bytes.try_into().ok()?))
        })
    }
    /// Recover linker-supplied entry addresses even after stripping Mach-O names.
    pub fn function_starts(&self) -> Result<Vec<u64>, Error> {
        let object::File::MachO64(file) = &self.file else {
            return Ok(Vec::new());
        };
        let Some(text) = file
            .segments()
            .find(|s| s.name().ok().flatten() == Some("__TEXT"))
        else {
            return Ok(Vec::new());
        };
        let mut commands = file.macho_load_commands()?;
        let mut result = Vec::new();
        while let Some(cmd) = commands.next()? {
            if cmd.cmd() != object::macho::LC_FUNCTION_STARTS {
                continue;
            }
            let data: &object::macho::LinkeditDataCommand<object::Endianness> = cmd.data()?;
            let mut iter = data.function_starts(file.endian(), file.data(), text.address())?;
            while let Some(address) = iter.next()? {
                if self.info.sections.iter().any(|s| {
                    s.code
                        && address
                            .checked_sub(s.address)
                            .is_some_and(|offset| offset < s.file_size.min(s.size))
                }) {
                    result.push(address);
                }
            }
        }
        Ok(result)
    }
    pub fn text_symbols(&self) -> Vec<Symbol> {
        self.definitions(true)
    }

    fn definitions(&self, only_text: bool) -> Vec<Symbol> {
        let mut symbols: Vec<_> = self
            .file
            .symbols()
            .chain(self.file.dynamic_symbols())
            .filter(|s| s.is_definition() && (!only_text || s.kind() == object::SymbolKind::Text))
            .filter_map(|s| {
                let name = s.name_bytes().ok()?;
                if name.is_empty() {
                    return None;
                }
                Some(Symbol {
                    address: s.address(),
                    name: String::from_utf8_lossy(name).into_owned(),
                    size: s.size(),
                })
            })
            .collect();
        symbols.sort_unstable();
        symbols.dedup();
        symbols
    }

    /// ELF mapping symbols override the default entry state. M-profile CPUs
    /// support Thumb only, even when the ELF entry denotes a vector table.
    pub fn thumb_at(&self, address: u64) -> bool {
        if self.file.architecture() != Architecture::Arm {
            return false;
        }
        if address & 1 != 0 {
            return true;
        }
        if let Some(section) = self
            .file
            .sections()
            .find(|s| address.wrapping_sub(s.address()) < s.size() && s.kind() == SectionKind::Text)
            && let Some((_, thumb)) = self
                .file
                .symbols()
                .filter(|s| s.section_index() == Some(section.index()) && s.address() <= address)
                .filter_map(|s| {
                    Some((
                        s.address(),
                        match s.name().ok()?.split('.').next()? {
                            "$t" => true,
                            "$a" => false,
                            _ => return None,
                        },
                    ))
                })
                .max()
        {
            return thumb;
        }
        self.file.entry() & 1 != 0
            || self
                .file
                .section_by_name(".ARM.attributes")
                .and_then(|s| s.data().ok())
                .is_some_and(|a| a.windows(2).any(|w| w == [7, b'M']))
    }

    /// Decode a single contiguous run, defaulting to the image entry point.
    pub fn disassemble(&self, start: Option<u64>, count: usize) -> Result<Listing, Error> {
        if !(1..=MAX_COUNT).contains(&count) {
            return Err(Error::Count);
        }
        let start = start.or(self.info.entry).ok_or(Error::NoEntry)?;
        let thumb = self.thumb_at(start);
        let start = if thumb { start & !1 } else { start };
        let bytes = self.code_bytes(start)?;
        if !self.info.little_endian {
            return Err(Error::UnsupportedCpu);
        }
        match self.file.architecture() {
            Architecture::Arm => decode::arm32(bytes, start, count, thumb),
            Architecture::I386 => decode::x86_mode(bytes, start, count, 32),
            Architecture::X86_64 => decode::x86(bytes, start, count),
            Architecture::Aarch64 => decode::arm(bytes, start, count),
            _ => Err(Error::UnsupportedCpu),
        }
    }

    /// File-backed bytes from this virtual address to the end of its text section.
    pub fn code_bytes(&self, start: u64) -> Result<&'a [u8], Error> {
        let mut code = None;
        for section in self
            .file
            .sections()
            .filter(|s| s.kind() == SectionKind::Text)
        {
            let Some(delta) = start.checked_sub(section.address()) else {
                continue;
            };
            if delta >= section.size() {
                continue;
            }
            let bytes = section.data()?;
            let end = section.size().min(bytes.len() as u64) as usize;
            if delta >= end as u64 {
                continue;
            }
            if code.replace(&bytes[delta as usize..end]).is_some() {
                return Err(Error::Ambiguous(start));
            }
        }
        code.ok_or(Error::Unmapped(start))
    }
}

// LC_MAIN stores an offset. Legacy LC_UNIXTHREAD already supplies a PC.
fn entry_address(file: &object::File<'_>, sections: &[Section]) -> Result<Option<u64>, Error> {
    let entry = file.entry();
    if entry == 0 || (file.format() == BinaryFormat::Pe && entry == file.relative_address_base()) {
        return Ok(None);
    }
    let mut commands = match file {
        object::File::MachO32(f) => f.macho_load_commands()?,
        object::File::MachO64(f) => f.macho_load_commands()?,
        _ => return Ok(Some(entry)),
    };
    while let Some(cmd) = commands.next()? {
        if cmd.entry_point()?.is_some() {
            return Ok(sections.iter().filter(|s| s.code).find_map(|s| {
                let delta = entry.checked_sub(s.file_offset?)?;
                if delta >= s.file_size.min(s.size) {
                    return None;
                }
                s.address.checked_add(delta)
            }));
        }
        if cmd.unix_thread()?.is_some() {
            break;
        }
    }
    Ok(Some(entry))
}

impl<'a> Image<'a> {
    /// Darwin's 64-bit tlv_descriptor occupies three machine words.
    /// Require a complete, aligned entry in the actual descriptor table.
    pub fn is_tlv_descriptor(&self, address: u64) -> bool {
        if self.file.format() != BinaryFormat::MachO
            || !self.file.is_64()
            || !address.is_multiple_of(8)
        {
            return false;
        }
        let mut matches = self.file.sections().filter(|s| {
            address
                .checked_sub(s.address())
                .is_some_and(|n| n < s.size())
        });
        let Some(s) = matches.next() else {
            return false;
        };
        matches.next().is_none()
            && matches!(s.flags(), object::SectionFlags::MachO { flags }
                if flags & object::macho::SECTION_TYPE == object::macho::S_THREAD_LOCAL_VARIABLES)
            && s.size().is_multiple_of(24)
            && (address - s.address()).is_multiple_of(24)
            && s.data().is_ok_and(|data| data.len() as u64 == s.size())
    }

    /// Return a bounded slice from a single constant-data section. Refuse
    /// overlapping sections, mutable storage and partially file-backed ranges.
    pub fn constant_data(&self, address: u64, len: usize) -> Option<&'a [u8]> {
        let end = address.checked_add(len as u64)?;
        let mut sections = self.file.sections().filter(|s| {
            s.address() < end
                && s.address().saturating_add(s.size()) > address
                && s.kind() != SectionKind::Debug
        });
        let s = sections.next()?;
        if sections.next().is_some() || end > s.address().checked_add(s.size())? {
            return None;
        }
        if self.info.format == "MachO" {
            if s.segment_name().ok()?? != "__TEXT" || s.name().ok()? != "__const" {
                return None;
            }
        } else if s.kind() != SectionKind::ReadOnlyData {
            return None;
        }
        let offset = usize::try_from(address.checked_sub(s.address())?).ok()?;
        s.data().ok()?.get(offset..offset.checked_add(len)?)
    }
}
