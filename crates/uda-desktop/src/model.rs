use crate::{analysis::Analysis, data::DataRows};
use self_cell::self_cell;
use std::sync::Arc;
use std::{collections::BTreeSet, path::PathBuf};
use uda_core::{Image, Listing, Section, Stop};

self_cell! {
    pub(crate) struct Binary {
        owner: Vec<u8>,
        #[covariant]
        dependent: Image,
    }
}

pub struct Name {
    pub address: u64,
    pub full: String,
    pub short: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum View {
    Assembly,
    Hex,
    Pseudocode,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Position {
    pub address: u64,
    pub view: View,
}

#[derive(Default, Clone)]
pub struct Viewport {
    pub offset: Option<eframe::egui::Vec2>,
    pub selection: crate::selection::Selection,
    pub token: String,
    pub cursor: Option<usize>,
}

#[derive(Clone)]
pub struct Visit {
    pub position: Position,
    viewport: Viewport,
    listing: Option<Arc<Listing>>,
}
#[derive(Default)]
pub struct Tab {
    pub visit: Option<Visit>,
    back: Vec<Visit>,
    forward: Vec<Visit>,
}

pub struct Document {
    pub book: crate::notebook::Book,
    pub(crate) data: Arc<Binary>,
    pub analysis: Analysis,
    pub data_rows: DataRows,
    data_section: Option<u64>,
    pub path: PathBuf,
    pub names: Vec<Name>,
    pub strings: Vec<uda_core::StringLiteral>,
    pub marks: BTreeSet<u64>,
    pub position: Position,
    pub listing: Option<Arc<Listing>>,
    pub viewport: Viewport,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub back: Vec<Visit>,
    pub forward: Vec<Visit>,
    pub reveal: bool,
}

pub fn span(section: &Section, address: u64) -> Option<u64> {
    let delta = address.checked_sub(section.address)?;
    (delta < section.size.min(section.file_size)).then_some(delta)
}

pub fn parse_va(text: &str) -> Result<u64, String> {
    let s = text.trim();
    u64::from_str_radix(
        s.strip_prefix("0x")
            .or_else(|| s.strip_prefix("0X"))
            .unwrap_or(s),
        16,
    )
    .map_err(|_| "Enter a hexadecimal virtual address".into())
}

// Split paths outside generic arguments so nested types stay with the function.
fn short_name(full: &str) -> &str {
    let mut depth = 0usize;
    for (i, c) in full.char_indices().rev() {
        match c {
            '>' => depth += 1,
            '<' => depth = depth.saturating_sub(1),
            ':' if depth == 0 && full[..i].ends_with(':') => {
                let suffix = &full[i + 1..];
                if !suffix.starts_with('<') {
                    return suffix;
                }
            }
            _ => {}
        }
    }
    full
}

impl Name {
    pub fn new(address: u64, full: String) -> Self {
        let short = short_name(&full).to_owned();
        Self {
            address,
            full,
            short,
        }
    }
}
impl Drop for Document {
    fn drop(&mut self) {
        self.analysis.cancel();
    }
}
impl Document {
    pub fn describe(&self, a: u64) -> String {
        if let Some(alias) = self.book.aliases.get(&a) {
            return alias.clone();
        }
        if let Some(i) = self.string_index(a) {
            let lit = &self.strings[i];
            return format!(
                "{}   \"{}\"",
                crate::data::label_for(lit),
                &lit.text[..lit.text.floor_char_boundary(96)]
            );
        }
        if let Some(i) = self.analysis.function_at(a) {
            let f = &self.analysis.functions[i];
            if f.address == a {
                return f.full.clone();
            }
            return format!("{}+{:#x}", f.full, a - f.address);
        }
        self.name(a)
            .map_or_else(|| format!("{a:#x}"), |n| n.full.clone())
    }
    pub fn open(path: PathBuf) -> Result<Self, String> {
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        let data =
            Binary::try_new(bytes, |bytes| Image::parse(bytes)).map_err(|e| e.to_string())?;
        let image = data.borrow_dependent();
        let names = image
            .symbols()
            .into_iter()
            .map(|s| {
                let full = format!("{:#}", rustc_demangle::demangle(&s.name));
                let short = short_name(&full).to_owned();
                Name {
                    address: s.address,
                    full,
                    short,
                }
            })
            .collect();
        let strings = image.strings();
        let mut analysis = Analysis::default();
        if let Some(p) = crate::semantic::cache_path(&image.info().sha256)
            && let Ok(text) = std::fs::read_to_string(p.with_extension("visits"))
        {
            for line in text.lines() {
                if let Some((a, s)) = line.split_once(' ')
                    && let Ok(a) = u64::from_str_radix(a, 16)
                {
                    analysis.opened.insert(a, s == "1");
                }
            }
        }
        let mut doc = Self {
            book: crate::notebook::Book::load(&image.info().sha256),
            strings,
            data: Arc::new(data),
            analysis,
            data_rows: DataRows::default(),
            data_section: None,
            path,
            names,
            marks: BTreeSet::new(),
            position: Position {
                address: 0,
                view: View::Hex,
            },
            listing: None,
            viewport: Default::default(),
            tabs: vec![Tab::default()],
            active: 0,
            back: vec![],
            forward: vec![],
            reveal: true,
        };
        let first = doc
            .info()
            .sections
            .iter()
            .filter(|s| s.file_offset.is_some() && span(s, s.address).is_some())
            .min_by_key(|s| !s.code)
            .map(|s| s.address)
            .ok_or("No file-backed sections")?;
        let start = doc
            .info()
            .entry
            .filter(|a| doc.section(*a).is_some())
            .unwrap_or(first);
        doc.move_to(Position {
            address: start,
            view: View::Assembly,
        })
        .or_else(|_| {
            doc.move_to(Position {
                address: start,
                view: View::Hex,
            })
        })?;
        Ok(doc)
    }
    pub fn info(&self) -> &uda_core::Info {
        self.data.borrow_dependent().info()
    }
    pub fn section(&self, a: u64) -> Option<&Section> {
        self.info()
            .sections
            .iter()
            .find(|s| s.file_offset.is_some() && span(s, a).is_some())
    }
    pub fn bytes(&self, s: &Section) -> Option<&[u8]> {
        let offset = usize::try_from(s.file_offset?).ok()?;
        let len = usize::try_from(s.size.min(s.file_size)).ok()?;
        self.data
            .borrow_owner()
            .get(offset..offset.checked_add(len)?)
    }
    pub fn string_index(&self, address: u64) -> Option<usize> {
        self.strings
            .partition_point(|s| s.address <= address)
            .checked_sub(1)
            .filter(|&i| self.strings[i].contains(address))
    }
    pub fn name(&self, a: u64) -> Option<&Name> {
        self.names
            .binary_search_by_key(&a, |n| n.address)
            .ok()
            .map(|i| &self.names[i])
    }
    pub fn toggle(&mut self) {
        let a = self.position.address;
        if !self.marks.remove(&a) {
            self.marks.insert(a);
        }
    }
    fn move_to(&mut self, p: Position) -> Result<(), String> {
        self.install(p, None)
    }
    fn install(&mut self, p: Position, saved: Option<Arc<Listing>>) -> Result<(), String> {
        let s = self
            .section(p.address)
            .ok_or_else(|| format!("{:#x} is outside file-backed sections", p.address))?;
        self.bytes(s).ok_or("Section extends beyond file")?;
        if p.view == View::Pseudocode && !s.code {
            return Err("Select a function or instruction to decompile".into());
        }
        let listing = if saved.is_some() {
            saved
        } else if p.view == View::Assembly && s.code {
            let image = self.data.borrow_dependent();
            // Keep preceding instructions visible when following an xref.
            // Only use this context if decoding actually reaches the selected VA.
            let context = self
                .analysis
                .function_at(p.address)
                .map(|i| self.analysis.functions[i].address)
                .filter(|&start| start < p.address && p.address - start < 2048)
                .and_then(|start| image.disassemble(Some(start), 512).ok())
                .filter(|l| l.instructions.iter().any(|i| i.address == p.address));
            let l = match context {
                Some(l) => l,
                None => image
                    .disassemble(Some(p.address), 512)
                    .map_err(|e| e.to_string())?,
            };
            if l.instructions.is_empty() {
                return Err("Could not decode this address. Try Hex view.".into());
            }
            Some(Arc::new(l))
        } else {
            None
        };
        if p.view == View::Assembly && !s.code && self.data_section != Some(s.address) {
            let address = s.address;
            self.data_rows = DataRows::new(s, self.bytes(s).unwrap(), &self.strings);
            self.data_section = Some(address);
        }
        if p.view == View::Pseudocode {
            self.analysis.request(p.address);
        } else {
            self.analysis.cancel();
        }
        self.viewport = Viewport::default();
        self.position = p;
        self.listing = listing;
        self.reveal = true;
        Ok(())
    }
    fn snapshot(&self) -> Visit {
        Visit {
            position: self.position,
            viewport: self.viewport.clone(),
            listing: self.listing.clone(),
        }
    }
    pub fn navigate(&mut self, p: Position) -> Result<(), String> {
        let old = self.snapshot();
        self.move_to(p)?;
        if old.position != p {
            self.back.push(old);
            if self.back.len() > 128 {
                self.back.remove(0);
            }
            self.forward.clear();
        }
        Ok(())
    }
    fn restore(&mut self, v: Visit) -> Result<(), String> {
        self.install(v.position, v.listing)?;
        self.viewport = v.viewport;
        Ok(())
    }
    pub fn history(&mut self, back: bool) -> Result<(), String> {
        let src = if back { &self.back } else { &self.forward };
        if let Some(v) = src.last().cloned() {
            let old = self.snapshot();
            self.restore(v)?;
            if back {
                self.back.pop();
                self.forward.push(old);
            } else {
                self.forward.pop();
                self.back.push(old);
            }
        }
        Ok(())
    }
    pub fn tab_position(&self, i: usize) -> Position {
        self.tabs[i]
            .visit
            .as_ref()
            .map_or(self.position, |v| v.position)
    }
    pub fn duplicate(&mut self) {
        let v = self.snapshot();
        self.tabs.push(Tab {
            visit: Some(v),
            ..Default::default()
        });
        self.activate(self.tabs.len() - 1);
    }
    pub fn activate(&mut self, i: usize) {
        if i == self.active || i >= self.tabs.len() {
            return;
        }
        let old = self.snapshot();
        let Some(v) = self.tabs[i].visit.take() else {
            return;
        };
        // Visits only refer to validated locations in this immutable document.
        if self.restore(v.clone()).is_err() {
            self.tabs[i].visit = Some(v);
            return;
        }
        self.tabs[self.active] = Tab {
            visit: Some(old),
            back: std::mem::take(&mut self.back),
            forward: std::mem::take(&mut self.forward),
        };
        self.active = i;
        self.back = std::mem::take(&mut self.tabs[i].back);
        self.forward = std::mem::take(&mut self.tabs[i].forward);
    }
    pub fn close_tab(&mut self, i: usize) {
        if self.tabs.len() <= 1 || i >= self.tabs.len() {
            return;
        }
        if self.active == i {
            self.activate(if i == 0 { 1 } else { i - 1 });
        }
        self.tabs.remove(i);
        if self.active > i {
            self.active -= 1
        }
    }
    pub fn next(&self) -> Option<u64> {
        self.listing
            .as_ref()
            .filter(|l| l.stop == Stop::Limit)
            .map(|l| l.next_address)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_generic_name() {
        assert_eq!(
            short_name("io::write::<std::io::StdoutLock>"),
            "write::<std::io::StdoutLock>"
        );
    }
    #[test]
    fn address_input() {
        assert_eq!(parse_va(" 0Xff "), Ok(255));
        assert_eq!(parse_va("10"), Ok(16));
        assert!(parse_va("-1").is_err());
    }
    #[test]
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    fn navigation_is_transactional() {
        let mut d = Document::open(std::env::current_exe().unwrap()).unwrap();
        let start = d.position;
        assert_eq!(start.view, View::Assembly);
        d.toggle();
        let hex = Position {
            view: View::Hex,
            ..start
        };
        d.navigate(hex).unwrap();
        assert!(
            d.navigate(Position {
                address: u64::MAX,
                ..hex
            })
            .is_err()
        );
        assert_eq!(d.position, hex);
        d.history(true).unwrap();
        assert_eq!(d.position, start);
        d.history(false).unwrap();
        assert_eq!(d.position, hex);
        assert!(d.marks.contains(&start.address));
    }
}
