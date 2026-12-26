//! Child layouts belong to an exact parameter and byte offset. Identical
//! outer layouts can contain pointers to completely unrelated records.
use super::*;
use ssa::Term;

// Zero denotes an unused slot. Encode offset zero as one. Keeping a
// fixed bound also limits recursive traversal of self-referential records.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Path([u16; 6]);
impl Path {
    pub(super) fn push(mut self, off: i64) -> Option<Self> {
        if !(0..=4096).contains(&off) {
            return None;
        }
        *self.0.iter_mut().find(|v| **v == 0)? = off as u16 + 1;
        Some(self)
    }
    pub(super) fn offsets(self) -> impl Iterator<Item = i64> {
        self.0
            .into_iter()
            .take_while(|&x| x != 0)
            .map(|x| i64::from(x) - 1)
    }
    fn append(mut self, other: Self) -> Option<Self> {
        for part in other.0.into_iter().take_while(|&x| x != 0) {
            self = self.push(i64::from(part) - 1)?;
        }
        Some(self)
    }
}

impl Index {
    pub(super) fn collect_children(
        &mut self,
        session: &Session<'_, '_>,
        graphs: &BTreeMap<u64, Graph>,
        edges: &BTreeMap<Key, BTreeSet<Key>>,
    ) {
        let mut children = BTreeMap::<(Key, Path), Layout>::new();
        let mut prefixes = BTreeMap::<Key, BTreeSet<(Key, Path)>>::new();
        let mut fuel = 65536usize;
        for (&entry, g) in graphs {
            if !self.summaries.contains_key(&entry)
                || !self
                    .layouts
                    .range((entry, 0)..=(entry, 7))
                    .any(|(_, l)| !l.conflict && l.fields.values().any(|f| f.bits == 64 && f.read))
            {
                continue;
            }
            let obs = flow::collect(session, g, self, &Context::default(), true, false);
            for (key, l) in obs.children {
                children.entry(key).or_default().merge(&l);
            }
            for (key, callee) in obs.child_calls {
                prefixes.entry(callee).or_default().insert(key);
                if let Some(l) = self.layouts.get(&callee) {
                    children.entry(key).or_default().merge(l);
                }
            }
        }
        // A wrapper can add constraints to its own view. Do not push
        // those requirements down into unrelated callers of the callee.
        let mut work: VecDeque<_> = children.keys().copied().collect();
        while let Some((key, off)) = work.pop_front() {
            let layout = children[&(key, off)].clone();
            let direct = edges
                .get(&key)
                .into_iter()
                .flatten()
                .map(|&user| (user, off));
            let nested = prefixes
                .get(&key)
                .into_iter()
                .flatten()
                .filter_map(|&(user, prefix)| Some((user, prefix.append(off)?)));
            for (user, off) in direct.chain(nested) {
                if fuel == 0 {
                    return;
                }
                fuel -= 1;
                let dest = children.entry((user, off)).or_default();
                let old = dest.clone();
                dest.merge(&layout);
                if *dest != old {
                    work.push_back((user, off));
                }
            }
        }
        self.children = children;
    }

    pub(super) fn apply_children(&self, s: &mut Ssa, entry: u64) {
        let mut paths: BTreeMap<_, _> = s
            .inputs
            .iter()
            .filter_map(|&id| {
                let n = Abi::Arm64
                    .args()
                    .iter()
                    .position(|&r| r == s.values[id].location)?;
                Some((id, (n as u8, Path::default())))
            })
            .collect();
        for (id, v) in s.values.iter_mut().enumerate() {
            let Op::Assign(Term::Unary(load, addr)) = &v.op else {
                continue;
            };
            if load != "load64"
                || v.bits != 64
                || !matches!(v.ty, Type::Pointer { .. } | Type::Bits(64) | Type::Unknown)
            {
                continue;
            }
            let (base, offset) = match addr.as_ref() {
                Term::Value(x, 64) => (*x, 0),
                Term::Binary("+", x, k) => {
                    let (Term::Value(x, 64), Term::Const(k)) = (x.as_ref(), k.as_ref()) else {
                        continue;
                    };
                    (*x, *k as u64)
                }
                _ => continue,
            };
            let Some(&(n, path)) = paths.get(&base) else {
                continue;
            };
            let Some(next) = path.push(offset as i64) else {
                continue;
            };
            let Some(outer) = s.records.get(&base) else {
                continue;
            };
            if offset == 0 && outer.table.is_some()
                || !outer
                    .fields
                    .iter()
                    .any(|f| f.offset == offset && f.bits == 64 && f.read)
            {
                continue;
            }
            if let Some(child) = self
                .children
                .get(&((entry, n), next))
                .and_then(|l| l.record(None, None, false))
            {
                v.ty = Type::Pointer { access_bits: None };
                s.records.insert(id, child);
                paths.insert(id, (n, next));
            }
        }
    }
}

impl Index {
    // Each link is tied to one parameter, never to a structural name.
    // A single pointer-valued slot at offset zero can stand for a pointer
    // chain. Do not turn a multi-field object into a pointer-to-pointer.
    pub(super) fn parameter_views(&self, s: &mut Ssa, entry: u64) {
        for &id in &s.inputs {
            let value = &s.values[id];
            let Some(n) = Abi::Arm64.args().iter().position(|&r| r == value.location) else {
                continue;
            };
            let key = (entry, n as u8);
            let Some(mut layout) = self.layouts.get(&key) else {
                continue;
            };
            if !matches!(value.ty, Type::Pointer { .. }) || s.records.contains_key(&id) {
                continue;
            }
            let mut view = ssa::ParameterView::default();
            for (&off, widths) in &layout.widths {
                if widths.len() > 1 {
                    view.overlays.insert(off, widths.iter().copied().collect());
                }
            }
            let mut path = Path::default();
            while !layout.conflict {
                let Some(first) = layout.fields.values().next() else {
                    break;
                };
                if layout
                    .fields
                    .values()
                    .any(|f| f.bits != first.bits || f.offset % u64::from(f.bits / 8) != 0)
                {
                    break;
                }
                if path == Path::default() && layout.fields.len() >= 3 {
                    view.elements = layout.fields.keys().copied().collect();
                }
                view.dereferences.push(first.bits);
                if layout.fields.len() != 1
                    || first.offset != 0
                    || first.bits != 64
                    || !first.read
                    || first.written
                {
                    break;
                }
                let Some(next) = path.push(0) else { break };
                let Some(child) = self.children.get(&(key, next)) else {
                    break;
                };
                if child.conflict || child.fields.is_empty() {
                    break;
                }
                path = next;
                layout = child;
            }
            if view.dereferences.len() < 2 {
                view.dereferences.clear();
            }
            if view != ssa::ParameterView::default() {
                s.views.insert(id, view);
            }
        }
    }
}
