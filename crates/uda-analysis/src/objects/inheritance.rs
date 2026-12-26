//! Itanium class descriptors form a graph. Preserve shared virtual bases
//! by descriptor identity instead of recursively cloning every path.
use super::*;
use uda_core::ClassInfoKind;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BaseClass {
    pub descriptor: u64,
    pub name: String,
    pub public: bool,
    /// Byte displacement for a non-virtual base only.
    pub offset: Option<i64>,
    /// Signed displacement from the vtable address point to the vbase word.
    pub virtual_slot: Option<i64>,
}
#[derive(Debug, Serialize)]
pub struct ClassTable {
    pub address: u64,
    pub subobject_offset: u64,
    pub methods: Vec<u64>,
}
#[derive(Debug, Serialize)]
pub struct Class {
    pub descriptor: u64,
    pub name: String,
    pub bases: Vec<BaseClass>,
    pub tables: Vec<ClassTable>,
    pub subobjects: Option<Vec<Subobject>>,
    pub diamond: bool,
    pub repeated_base: bool,
}

fn word(image: &Image<'_>, addr: u64) -> Option<i64> {
    Some(i64::from_le_bytes(
        image.class_data(addr)?.get(..8)?.try_into().ok()?,
    ))
}

fn name(image: &Image<'_>, addr: u64) -> Option<String> {
    let bytes = image.class_data(image.table_pointer(addr.checked_add(8)?)?)?;
    let n = bytes.iter().take(1024).position(|&b| b == 0)?;
    let raw = std::str::from_utf8(&bytes[..n]).ok()?;
    let text = display_symbol(&format!("__ZTV{raw}"));
    let class = text.strip_prefix("{vtable(")?.strip_suffix(")}")?;
    (!class.is_empty() && class.len() <= 512 && !class.chars().any(char::is_control))
        .then(|| class.to_owned())
}

fn parse(
    image: &Image<'_>,
    names: &BTreeMap<u64, String>,
    addr: u64,
    kind: ClassInfoKind,
    fuel: &mut usize,
) -> Option<Class> {
    let mut class = Class {
        descriptor: addr,
        name: names.get(&addr)?.clone(),
        bases: vec![],
        tables: vec![],
        subobjects: None,
        diamond: false,
        repeated_base: false,
    };
    let mut edge = |slot, flags: i64| -> Option<()> {
        let descriptor = image.table_pointer(slot)?;
        if descriptor == addr || flags & 0xfc != 0 {
            return None;
        }
        let virtual_base = flags & 1 != 0;
        let displacement = flags >> 8;
        if virtual_base && (displacement > -24 || displacement % 8 != 0)
            || !virtual_base && displacement < 0
        {
            return None;
        }
        class.bases.push(BaseClass {
            descriptor,
            name: names.get(&descriptor)?.clone(),
            public: flags & 2 != 0,
            offset: (!virtual_base).then_some(displacement),
            virtual_slot: virtual_base.then_some(displacement),
        });
        Some(())
    };
    match kind {
        ClassInfoKind::Root => {}
        ClassInfoKind::Single => edge(addr.checked_add(16)?, 2)?,
        ClassInfoKind::Multiple => {
            let header = word(image, addr.checked_add(16)?)? as u64;
            let count = header >> 32;
            if !(1..=1024).contains(&count) || header & 0xffff_fffc != 0 {
                return None;
            }
            *fuel = fuel.checked_sub(count as usize)?;
            class.diamond = header & 2 != 0;
            class.repeated_base = header & 1 != 0;
            for i in 0..count {
                let slot = addr.checked_add(24 + 16 * i)?;
                edge(slot, word(image, slot.checked_add(8)?)?)?;
            }
        }
    }
    Some(class)
}

impl Session<'_, '_> {
    /// Validated RTTI for this image, including classes with no emitted methods.
    pub fn classes(&self) -> &BTreeMap<u64, Class> {
        self.models.hierarchy.get_or_init(|| {
            let image = self.image;
            let descriptors = image.class_descriptors();
            if descriptors.is_empty() || descriptors.len() > 65536 {
                return BTreeMap::new();
            }
            let names = descriptors
                .keys()
                .filter_map(|&a| Some((a, name(image, a)?)))
                .collect();
            let mut fuel = 131072;
            let mut pending: BTreeMap<_, _> = descriptors
                .iter()
                .filter_map(|(&a, &kind)| Some((a, parse(image, &names, a, kind, &mut fuel)?)))
                .collect();
            // Accept only complete acyclic chains. Never infer a missing base.
            let mut classes = BTreeMap::new();
            for _ in 0..64 {
                let ready: Vec<_> = pending
                    .iter()
                    .filter(|(_, c)| c.bases.iter().all(|b| classes.contains_key(&b.descriptor)))
                    .map(|(&a, _)| a)
                    .collect();
                if ready.is_empty() {
                    break;
                }
                for a in ready {
                    classes.insert(a, pending.remove(&a).unwrap());
                }
            }
            let boundaries: BTreeMap<_, _> = image
                .symbols()
                .into_iter()
                .map(|s| (s.address, s.name.starts_with("__ZTC")))
                .collect();
            for (address, descriptor) in image.class_tables() {
                // Construction vtables have offsets for an enclosing object.
                if boundaries
                    .range(..address)
                    .next_back()
                    .is_some_and(|(_, construction)| *construction)
                {
                    continue;
                }
                let Some(class) = classes.get_mut(&descriptor) else {
                    continue;
                };
                let Some(top) = address.checked_sub(16).and_then(|a| word(image, a)) else {
                    continue;
                };
                if !(-0x40000000..=0).contains(&top) {
                    continue;
                }
                let mut methods = vec![];
                for i in 0..256 {
                    let Some(method) = address
                        .checked_add(i * 8)
                        .and_then(|a| image.table_pointer(a))
                    else {
                        break;
                    };
                    if !self.names.contains_key(&method) {
                        break;
                    }
                    methods.push(method);
                }
                if !methods.is_empty() {
                    class.tables.push(ClassTable {
                        address,
                        subobject_offset: top.unsigned_abs(),
                        methods,
                    });
                }
            }
            for c in classes.values_mut() {
                isolate_tables(image, c);
            }
            let mut budget = 131072usize;
            for id in classes.keys().copied().collect::<Vec<_>>() {
                let resolved = layout(image, &classes, &classes[&id], &mut budget);
                classes.get_mut(&id).unwrap().subobjects = resolved;
                if budget == 0 {
                    break;
                }
            }
            classes
        })
    }
}

#[derive(Debug, Serialize)]
pub struct Subobject {
    pub descriptor: u64,
    pub name: String,
    pub offset: u64,
    pub virtual_base: bool,
}

// Resolve vbase displacements in the most-derived object's table group.
// In a diamond both paths must refer to the same virtual subobject.
fn layout(
    image: &Image<'_>,
    classes: &BTreeMap<u64, Class>,
    root: &Class,
    budget: &mut usize,
) -> Option<Vec<Subobject>> {
    let mut tables = BTreeMap::new();
    for t in &root.tables {
        if tables.insert(t.subobject_offset, t.address).is_some() {
            return None;
        }
    }
    let mut visited = BTreeSet::new();
    let mut shared = BTreeMap::new();
    let mut work = vec![(root.descriptor, 0u64)];
    let mut out = vec![];
    let mut fuel = 4096usize;
    while let Some((id, offset)) = work.pop() {
        for base in &classes.get(&id)?.bases {
            fuel = fuel.checked_sub(1)?;
            *budget = budget.checked_sub(1)?;
            let delta = if let Some(slot) = base.virtual_slot {
                let addr = tables.get(&offset)?.checked_add_signed(slot)?;
                if image.table_pointer(addr).is_some() {
                    return None;
                }
                word(image, addr)?
            } else {
                base.offset?
            };
            let at = offset.checked_add_signed(delta)?;
            let virtual_base = base.virtual_slot.is_some();
            if at > 0x40000000
                || virtual_base
                    && shared
                        .insert(base.descriptor, at)
                        .is_some_and(|old| old != at)
            {
                return None;
            }
            if visited.insert((base.descriptor, at)) {
                out.push(Subobject {
                    descriptor: base.descriptor,
                    name: base.name.clone(),
                    offset: at,
                    virtual_base,
                });
                work.push((base.descriptor, at));
            }
        }
    }
    out.sort_by_key(|s| (s.offset, s.descriptor));
    Some(out)
}

// A stripped image can contain multiple primary address points for one
// descriptor. Look for the complete object's VTT directly after the group.
// Require its first entry to point back to that group's primary table.
fn isolate_tables(image: &Image<'_>, class: &mut Class) {
    if class
        .tables
        .iter()
        .filter(|t| t.subobject_offset == 0)
        .count()
        <= 1
    {
        return;
    }
    let mut selected = None;
    let mut first = None;
    for (n, t) in class.tables.iter().enumerate() {
        if t.subobject_offset == 0 {
            first = Some(n)
        }
        let Some(begin) = first else { continue };
        let next = t.address.checked_add(8 * t.methods.len() as u64);
        if next.and_then(|a| image.table_pointer(a)) == Some(class.tables[begin].address) {
            if selected.is_some() {
                selected = None;
                break;
            }
            selected = Some(begin..=n);
        }
    }
    if let Some(range) = selected {
        class.tables = class.tables.drain(range).collect();
    } else {
        // Ambiguous construction layouts are not complete-object tables.
        class.tables.clear();
    }
}

impl Index {
    // Match only offsets which are independently observed by methods on
    // both classes. In particular a secondary vptr is not a data member.
    // Do not assign ownership if multiple base layouts match the access.
    pub(super) fn inherited_fields(&self, s: &mut Ssa, classes: &BTreeMap<u64, Class>) {
        for (&id, r) in &s.records {
            let Some(t) = r.table.filter(|_| !r.bases.is_empty()) else {
                continue;
            };
            let mut owners = classes.values().filter(|c| {
                c.tables
                    .iter()
                    .any(|v| v.address == t && v.subobject_offset == 0)
            });
            let Some(owner) = owners.next() else { continue };
            if owners.next().is_some() {
                continue;
            }
            let Some(parts) = &owner.subobjects else {
                continue;
            };
            for f in &r.fields {
                if f.offset == 0 || parts.iter().any(|p| p.offset == f.offset) {
                    continue;
                }
                let mut candidates = parts.iter().filter_map(|part| {
                    let offset = f.offset.checked_sub(part.offset)?;
                    let base = classes.get(&part.descriptor)?;
                    let primary = base.tables.iter().find(|v| v.subobject_offset == 0)?;
                    let (_, layout) = self.classes.get(&primary.address)?;
                    let bf = layout.fields.get(&offset)?;
                    if layout.conflict || bf.bits != f.bits || offset < 8 {
                        return None;
                    }
                    Some(ssa::InheritedField {
                        class: base.name.clone(),
                        descriptor: base.descriptor,
                        base_offset: part.offset,
                        field_offset: offset,
                        bits: f.bits,
                    })
                });
                if let Some(field) = candidates.next()
                    && candidates.next().is_none()
                {
                    s.views
                        .entry(id)
                        .or_default()
                        .inherited
                        .insert(f.offset, field);
                }
            }
        }
    }
}
