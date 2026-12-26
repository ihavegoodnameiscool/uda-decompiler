//! Byte-backed stack views. Preserve all operations and address identity.
//! A field describes observed storage, not a source-language type.
use super::*;

impl Printer<'_> {
    pub(super) fn storage_view(
        &mut self,
        base: Id,
        bytes: i64,
        local_bytes: i64,
    ) -> Option<String> {
        // A single straight-line output uses the dedicated array proof.
        if !self
            .s
            .values
            .iter()
            .any(|v| matches!(v.op, Op::Call { .. }))
        {
            return None;
        }
        let explicit = local_bytes < bytes;
        let mut read = false;
        let name = if explicit {
            "locals".to_owned()
        } else {
            self.names[base].clone()
        };
        let mut slots = BTreeMap::new();
        for v in &self.s.values {
            let (addr, bits) = match &v.op {
                Op::Store { address, .. } => (address, v.bits),
                Op::Assign(Term::Unary(op, p)) if op.starts_with("load") => {
                    (&**p, op[4..].parse::<u8>().ok()?)
                }
                _ => continue,
            };
            let offset = match addr {
                Term::Value(id, 64) if *id == base => 0,
                Term::Binary("+", b, k) if **b == Term::Value(base, 64) => {
                    let Term::Const(n) = **k else { return None };
                    n
                }
                _ => continue,
            };
            if offset >= local_bytes {
                continue;
            }
            read |= matches!(v.op, Op::Assign(_));
            if !matches!(bits, 8 | 16 | 32 | 64 | 128) {
                return None;
            }
            let size = i64::from(bits / 8);
            if offset < 0
                || offset % size != 0
                || offset.checked_add(size)? > local_bytes
                || slots.insert(offset, bits).is_some_and(|old| old != bits)
            {
                return None;
            }
        }
        if explicit && !read || !(2..=32).contains(&slots.len()) {
            return None;
        }
        let mut fields = Vec::new();
        let mut names = BTreeMap::new();
        let mut cursor = 0;
        let mut iter = slots.into_iter().peekable();
        while let Some((start, bits)) = iter.next() {
            if start < cursor {
                return None;
            }
            if start > cursor {
                fields.push(format!("u8 gap_{cursor:x}[{}];", start - cursor));
            }
            let step = i64::from(bits / 8);
            let mut count = 1;
            while iter.peek() == Some(&(start + step * count, bits)) {
                count += 1;
                iter.next();
            }
            let field = format!("slot_{start:x}");
            let suffix = if count == 1 {
                String::new()
            } else {
                format!("[{count}]")
            };
            fields.push(format!("bits{bits} {field}{suffix};"));
            for j in 0..count {
                let sub = if count == 1 {
                    String::new()
                } else {
                    format!("[{j}]")
                };
                names.insert(
                    (base, (start + j * step) as u64, bits),
                    format!("{name}.{field}{sub}"),
                );
            }
            cursor = start + count * step;
        }
        self.storage.extend(names);
        if explicit {
            return Some(format!(
                "union {{\n        u8 frame[{bytes}];\n        struct {{\n            {}\n        }} locals;\n    }};",
                fields.join("\n            ")
            ));
        }
        self.names[base] = format!("{name}.bytes");
        Some(format!(
            "union {{\n        u8 bytes[{bytes}];\n        struct {{\n            {}\n        }};\n    }} {name};",
            fields.join("\n            ")
        ))
    }
}

// A pre-indexed save followed by a second allocation has three SP
// identities. Represent them as offsets in one object. Dynamic accesses
// can still overlap the saves, so retain the actual stores and loads.
impl Printer<'_> {
    pub(super) fn split_storage(&mut self, g: &Graph) -> Option<String> {
        let layout = local_region::entry_layout(g)?;
        let (local, last) = local_region::allocation(g)?;
        let input = self
            .s
            .values
            .iter()
            .position(|v| v.location == "sp" && matches!(v.op, Op::Input))?;
        let mut defs = self.s.blocks.first()?.steps.iter().filter_map(|&id| {
            let v = &self.s.values[id];
            (v.location == "sp" && layout.saves.contains(&v.address)).then_some((id, v))
        });
        let (save, a) = defs.next()?;
        let (base, b) = defs.next()?;
        if defs.next().is_some() || b.address != last {
            return None;
        }
        let Op::Assign(Term::Binary("+", src, k)) = &a.op else {
            return None;
        };
        let Term::Const(delta @ -1024..=-16) = **k else {
            return None;
        };
        let n = -delta;
        if **src != Term::Value(input, 64)
            || n % 16 != 0
            || !matches!(&b.op,Op::Assign(Term::Binary("-",x,y)) if **x==Term::Value(save,64)&&**y==Term::Const(local))
        {
            return None;
        }
        let size = local + n;
        let decl = self
            .storage_view(base, size, local)
            .unwrap_or_else(|| format!("u8 frame[{size}];"));
        self.names[input] = format!("(frame + {size})");
        self.names[save] = format!("(frame + {local})");
        self.names[base] = "frame".into();
        self.split_offsets.extend([(input, size), (save, local)]);
        self.inline.extend([save, base]);
        Some(decl)
    }
}
