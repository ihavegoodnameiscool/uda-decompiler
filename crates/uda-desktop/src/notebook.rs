//! Local, reversible analyst annotations. Never modify the source binary or
//! silently upgrade an inferred type to a proven fact in the IR.
use super::*;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io::Write, sync::Arc};

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Note {
    pub address: u64,
    pub kind: String,
    pub subject: String,
    pub text: String,
    pub evidence: Vec<String>,
    pub confirmed: bool,
}
#[derive(Default)]
pub struct Book {
    pub bindings: Arc<uda_analysis::reconstruction::Bindings>,
    pub stage: Option<(u64, serde_json::Value)>,
    pub undo: Vec<Vec<Note>>,
    pub items: Vec<Note>,
    pub revision: u64,
    pub comments: BTreeMap<u64, String>,
    pub aliases: BTreeMap<u64, String>,
    path: Option<PathBuf>,
    pub error: Option<String>,
    cache: std::cell::RefCell<Option<(Arc<analysis::Code>, Arc<analysis::Code>)>>,
}
pub fn identifier(s: &str) -> bool {
    s.len() <= 80
        && s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
impl Book {
    pub fn load(hash: &str) -> Self {
        let root = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
        let Some(root) = root else {
            return Self::default();
        };
        Self::at(
            PathBuf::from(root)
                .join(".uda/projects")
                .join(format!("{hash}.json")),
        )
    }
    pub fn at(path: PathBuf) -> Self {
        let mut b = Self {
            path: Some(path.clone()),
            ..Default::default()
        };
        match std::fs::read(path) {
            Ok(bytes) => match serde_json::from_slice::<Vec<Note>>(&bytes) {
                Ok(items) => b.install(items),
                Err(e) => b.error = Some(e.to_string()),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => b.error = Some(e.to_string()),
        }
        b
    }
    pub fn preview(items: Vec<Note>) -> Self {
        let mut b = Self::default();
        b.install(items);
        b
    }
    fn install(&mut self, items: Vec<Note>) {
        self.revision += 1;
        self.stage = None;
        self.bindings = Arc::new(
            items
                .iter()
                .filter(|n| n.kind == "binding" && n.confirmed)
                .filter_map(|n| {
                    Some((
                        (n.address, n.subject.clone()),
                        serde_json::from_str(&n.text).ok()?,
                    ))
                })
                .collect(),
        );
        self.comments = items
            .iter()
            .filter(|n| n.kind == "comment")
            .map(|n| (n.address, n.text.clone()))
            .collect();
        self.aliases = items
            .iter()
            .filter(|n| n.kind == "function")
            .map(|n| (n.address, n.text.clone()))
            .collect();
        self.items = items;
        self.cache.take();
    }
    pub fn save(&mut self, items: Vec<Note>) -> Result<(), String> {
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        let path = self.path.as_ref().ok_or("Home directory unavailable")?;
        let bytes = serde_json::to_vec_pretty(&items).map_err(|e| e.to_string())?;
        if bytes.len() > 4_000_000 {
            return Err("Notebook size limit reached".into());
        }
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(path.parent().unwrap())?;
            let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut f = opts.open(&tmp)?;
            let result = f
                .write_all(&bytes)
                .and_then(|_| f.sync_all())
                .and_then(|_| std::fs::rename(&tmp, path));
            if result.is_err() {
                let _ = std::fs::remove_file(tmp);
            }
            result
        };
        write().map_err(|e| e.to_string())?;
        self.undo.push(std::mem::take(&mut self.items));
        if self.undo.len() > 12 {
            self.undo.remove(0);
        }
        self.install(items);
        Ok(())
    }
    pub fn revert(&mut self) -> Result<(), String> {
        let last = self.undo.last().ok_or("Nothing to undo")?.clone();
        let history = std::mem::take(&mut self.undo);
        let result = self.save(last);
        self.undo = history;
        if result.is_ok() {
            self.undo.pop();
        }
        result
    }
    pub fn apply(&mut self) -> Result<(), String> {
        let (address, v) = self.stage.as_ref().ok_or("No proposal")?;
        let b: uda_analysis::reconstruction::Binding =
            serde_json::from_value(v["binding"].clone()).map_err(|e| e.to_string())?;
        let mut items = self.items.clone();
        items
            .retain(|n| !(n.kind == "binding" && n.address == *address && n.subject == b.register));
        items.push(Note {
            address: *address,
            kind: "binding".into(),
            subject: b.register,
            text: v["binding"].to_string(),
            confirmed: true,
            evidence: v["input"]["accesses"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| e["pc"].as_str().map(str::to_owned))
                .collect(),
        });
        self.save(items)
    }
    pub fn put(&mut self, note: Note) -> Result<(), String> {
        if self.items.iter().any(|old| {
            old.confirmed
                && old.address == note.address
                && old.kind == note.kind
                && old.subject == note.subject
                && matches!(
                    old.kind.as_str(),
                    "function" | "variable" | "structure" | "type"
                )
        }) {
            return Err("Unconfirm the existing annotation in Project before replacing it".into());
        }
        let mut items = self.items.clone();
        if matches!(
            note.kind.as_str(),
            "function" | "variable" | "type" | "structure"
        ) {
            items.retain(|old| {
                old.address != note.address || old.kind != note.kind || old.subject != note.subject
            });
        }
        items.push(note);
        self.save(items)
    }
    pub fn view(&self, base: &Arc<analysis::Code>) -> Arc<analysis::Code> {
        if self.items.is_empty() {
            return base.clone();
        }
        if let Some((old, c)) = &*self.cache.borrow()
            && Arc::ptr_eq(old, base)
        {
            return c.clone();
        }
        let rendered = Arc::new(pseudocode::annotated(base, self));
        self.cache.replace(Some((base.clone(), rendered.clone())));
        rendered
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    offset: u32,
    size: u32,
    name: String,
    ty: String,
}
pub fn layout(name: &str, mut fields: Vec<Field>) -> Result<String, String> {
    if !identifier(name) || fields.is_empty() || fields.len() > 32 {
        return Err("Invalid structure name or field count".into());
    }
    fields.sort_by_key(|f| f.offset);
    let mut end = 0;
    let mut seen = std::collections::BTreeSet::new();
    let mut text = format!("struct {name} {{");
    for f in fields {
        if f.offset < end
            || f.size == 0
            || !identifier(&f.name)
            || !seen.insert(f.name.clone())
            || f.ty.trim().is_empty()
            || !f
                .ty
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || " _*[]".contains(c))
        {
            return Err("Invalid or overlapping structure fields".into());
        }
        end = f.offset.checked_add(f.size).ok_or("Offset overflow")?;
        text.push_str(&format!(
            " +{:#x} {} {} [{} bytes];",
            f.offset, f.ty, f.name, f.size
        ));
    }
    Ok(text + " }")
}
