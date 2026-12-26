//! Linker-provided stub names. A local symbol with the same spelling is
//! never sufficient to give a call an external library's semantics.
use super::*;
use object::read::macho::Section as MachSection;
use object::{SymbolIndex, macho};

#[derive(Clone, Debug)]
pub struct Import {
    pub address: u64,
    pub name: String,
    pub library: Option<String>,
    pub size: u64,
}

// Decode the canonical AArch64 ELF PLT sequence. Check all operands,
// including the low address duplicated by the resolver's ADD.
fn arm_slot(pc: u64, bytes: &[u8]) -> Option<(u64, u64)> {
    let word = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let prefix = if word(0)? == 0xd503245f { 4 } else { 0 }; // bti c
    let a = word(prefix)?;
    let load = word(prefix + 4)?;
    let add = word(prefix + 8)?;
    if a & 0x9f00001f != 0x90000010
        || load & 0xffc003ff != 0xf9400211
        || add & 0xffc003ff != 0x91000210
    {
        return None;
    }
    let low = ((load >> 10) & 4095) * 8;
    if low != (add >> 10) & 4095 {
        return None;
    }
    let end = if word(prefix + 12)? == 0xd503219f {
        prefix + 16
    } else {
        prefix + 12
    };
    if word(end)? != 0xd61f0220 {
        return None;
    }
    let imm = (((a >> 5) & 0x7ffff) << 2) | ((a >> 29) & 3);
    let pages = ((imm << 11) as i32) >> 11;
    let page = pc.checked_add(prefix as u64)? & !4095;
    Some((
        page.checked_add_signed(i64::from(pages) * 4096)?
            .checked_add(u64::from(low))?,
        (end + 4) as u64,
    ))
}

impl Image<'_> {
    // Resolve the jump itself against its dynamic relocation. PLT order
    // alone is unreliable with CET, lazy binding and .plt.got entries.
    fn elf_stubs(&self) -> Result<Vec<Import>, Error> {
        use object::{ObjectSymbolTable, RelocationFlags, RelocationTarget};
        let object::File::Elf64(file) = &self.file else {
            return Ok(vec![]);
        };
        let Some(symbols) = file.dynamic_symbol_table() else {
            return Ok(vec![]);
        };
        let versions = file
            .elf_section_table()
            .versions(file.endian(), file.data())?;
        let mut slots = std::collections::BTreeMap::new();
        for (addr, rel) in file.dynamic_relocations().into_iter().flatten() {
            let RelocationFlags::Elf { r_type } = rel.flags() else {
                continue;
            };
            if !matches!(
                (self.file.architecture(), r_type),
                (
                    Architecture::X86_64,
                    object::elf::R_X86_64_JUMP_SLOT | object::elf::R_X86_64_GLOB_DAT
                ) | (
                    Architecture::Aarch64,
                    object::elf::R_AARCH64_JUMP_SLOT | object::elf::R_AARCH64_GLOB_DAT
                )
            ) {
                continue;
            }
            let RelocationTarget::Symbol(idx) = rel.target() else {
                continue;
            };
            let Ok(sym) = symbols.symbol_by_index(idx) else {
                continue;
            };
            if !sym.is_undefined() {
                continue;
            }
            let lib = versions
                .as_ref()
                .and_then(|v| {
                    v.version(v.version_index(file.endian(), idx))
                        .ok()
                        .flatten()
                })
                .and_then(|v| v.file())
                .and_then(|s| std::str::from_utf8(s).ok());
            slots.insert(addr, (sym.name()?, lib));
        }
        let mut out = vec![];
        for s in file.sections().filter(|s| {
            matches!(s.name(), Ok(".plt" | ".plt.got" | ".plt.sec"))
                && s.kind() == SectionKind::Text
        }) {
            if self.file.architecture() == Architecture::Aarch64 {
                let bytes = s.data()?;
                let mut offset = 0;
                while offset < bytes.len() {
                    let Some(address) = s.address().checked_add(offset as u64) else {
                        break;
                    };
                    if let Some((slot, size)) = arm_slot(address, &bytes[offset..]) {
                        if let Some(&(name, library)) = slots.get(&slot) {
                            out.push(Import {
                                address,
                                name: name.into(),
                                library: library.map(str::to_owned),
                                size,
                            });
                        }
                        offset += size as usize;
                    } else {
                        offset += 4
                    }
                }
                continue;
            }
            let stride = if s.name()? == ".plt.got" && s.align() < 16 {
                8
            } else {
                16
            };
            for (n, stub) in s.data()?.chunks_exact(stride).enumerate() {
                let Some(address) = s.address().checked_add((n * stride) as u64) else {
                    break;
                };
                let jump = stub.strip_prefix(&[0xf3, 0x0f, 0x1e, 0xfa]).unwrap_or(stub);
                let jump = jump.strip_prefix(&[0xf2]).unwrap_or(jump);
                let Some(disp) = jump.strip_prefix(&[0xff, 0x25]).and_then(|d| d.get(..4)) else {
                    continue;
                };
                let Some(slot) = address
                    .checked_add((stride - jump.len() + 6) as u64)
                    .and_then(|v| {
                        v.checked_add_signed(i32::from_le_bytes(disp.try_into().unwrap()).into())
                    })
                else {
                    continue;
                };
                if let Some(&(name, library)) = slots.get(&slot) {
                    out.push(Import {
                        address,
                        name: name.into(),
                        library: library.map(str::to_owned),
                        size: stride as u64,
                    });
                }
            }
        }
        Ok(out)
    }
    pub fn stub_imports(&self) -> Result<Vec<Import>, Error> {
        if matches!(
            self.file.architecture(),
            Architecture::X86_64 | Architecture::Aarch64
        ) && self.file.is_little_endian()
            && self.file.format() == BinaryFormat::Elf
        {
            return self.elf_stubs();
        }
        let object::File::MachO64(file) = &self.file else {
            return Ok(vec![]);
        };
        let e = file.endian();
        let mut commands = file.macho_load_commands()?;
        let mut libs = vec![];
        let mut table = None;
        while let Some(cmd) = commands.next()? {
            if let Some(dylib) = cmd.dylib()? {
                libs.push(cmd.string(e, dylib.dylib.name)?);
            }
            if let Some(dysym) = cmd.dysymtab()? {
                table = Some(dysym.indirect_symbols(e, file.data())?);
            }
        }
        let Some(table) = table else {
            return Ok(vec![]);
        };
        let flags = file.macho_header().flags.get(e);
        let two_level = flags & macho::MH_TWOLEVEL != 0 && flags & macho::MH_FORCE_FLAT == 0;
        let mut out = vec![];
        for s in file.sections() {
            let raw = s.macho_section();
            let stride = u64::from(raw.symbol_stub_size(e));
            if stride == 0 || !s.size().is_multiple_of(stride) || s.data()?.len() as u64 != s.size()
            {
                continue;
            }
            let Ok(indices) = raw.indirect_symbols(e, table) else {
                continue;
            };
            for (i, index) in indices.iter().enumerate() {
                let ix = index.get(e);
                if ix & (macho::INDIRECT_SYMBOL_LOCAL | macho::INDIRECT_SYMBOL_ABS) != 0 {
                    continue;
                }
                let Ok(symbol) = file.symbol_by_index(SymbolIndex(ix as usize)) else {
                    continue;
                };
                if !symbol.is_undefined() {
                    continue;
                }
                let Ok(name) = symbol.name() else { continue };
                let Some(address) = s.address().checked_add(i as u64 * stride) else {
                    continue;
                };
                let ordinal = (symbol.macho_symbol().n_desc.get(e) >> 8) as usize;
                let library = if two_level && (1..=253).contains(&ordinal) {
                    libs.get(ordinal - 1)
                        .and_then(|b| std::str::from_utf8(b).ok())
                        .map(str::to_owned)
                } else {
                    None
                };
                out.push(Import {
                    address,
                    name: name.into(),
                    library,
                    size: stride,
                });
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod arm_plt_tests {
    use super::*;
    #[test]
    fn require_matching_page_load_and_branch() {
        let mut stub = [
            0x10, 1, 0, 0x90, 0x11, 0x3e, 0x40, 0xf9, 0x10, 0xe2, 1, 0x91, 0x20, 2, 0x1f, 0xd6,
        ];
        assert_eq!(arm_slot(0x400a80, &stub), Some((0x420078, 16)));
        let mut bti = 0xd503245fu32.to_le_bytes().to_vec();
        bti.extend(stub);
        assert_eq!(arm_slot(0x400ffc, &bti), Some((0x421078, 20)));
        assert_eq!(arm_slot(0x400a80, &stub[..15]), None);
        stub[9] ^= 4;
        assert_eq!(arm_slot(0x400a80, &stub), None);
        stub[9] ^= 4;
        stub[12] ^= 32;
        assert_eq!(arm_slot(0x400a80, &stub), None);
    }
}
