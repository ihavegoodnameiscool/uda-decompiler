//! Bounded object summaries and type constraints between ABI positions.
use super::*;

// Conflict is absorbing. A use which disagrees with another path must
// never be overwritten by a third, late-arriving observation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Hint {
    Known(Type),
    Conflict,
}
impl Hint {
    fn merge(self, other: Self) -> Self {
        if self == other {
            return self;
        }
        if matches!(
            (self, other),
            (
                Self::Known(Type::Pointer { .. }),
                Self::Known(Type::Pointer { .. })
            )
        ) {
            return Self::Known(Type::Pointer { access_bits: None });
        }
        Self::Conflict
    }
}
impl Index {
    fn seed(&mut self, key: Key, ty: Type) {
        if matches!(
            ty,
            Type::Pointer { .. } | Type::Signed(_) | Type::Unsigned(_)
        ) {
            let hint = Hint::Known(ty);
            self.hints
                .entry(key)
                .and_modify(|v| *v = v.merge(hint))
                .or_insert(hint);
        }
    }
    fn propagate_types(
        &mut self,
        s: &Session<'_, '_>,
        graphs: &BTreeMap<u64, Graph>,
        edges: &BTreeMap<Key, BTreeSet<Key>>,
    ) {
        let mut seen = BTreeSet::new();
        // Reuse the SSA comparison/extension rules. Only standalone leaves
        // are seeds: no circular evidence from a provisional caller.
        for (&a, g) in graphs {
            for t in g.calls.iter().filter_map(|c| c.target) {
                if seen.insert(t)
                    && let Some(p) = s.known_signature(t)
                {
                    for (n, &ty) in p.parameters.iter().take(8).enumerate() {
                        self.seed((t, n as u8), ty);
                    }
                    self.seed((t, RESULT), p.result);
                }
            }
            if !g.calls.is_empty() || !g.warnings.is_empty() {
                continue;
            }
            if let Some(ssa) = ssa::build(
                g,
                s.abi,
                &BTreeMap::new(),
                &BTreeMap::new(),
                &[],
                None,
                &BTreeMap::new(),
            ) {
                for &id in &ssa.inputs {
                    let v = &ssa.values[id];
                    if let Some(n) = s.abi.args().iter().position(|&r| r == v.location) {
                        self.seed((a, n as u8), v.ty);
                    }
                }
                self.seed((a, RESULT), ssa.result);
            }
        }
        let mut queue: VecDeque<_> = self.hints.keys().copied().collect();
        let mut fuel = 262144;
        while let Some(k) = queue.pop_front() {
            let Some(users) = edges.get(&k) else { continue };
            let source = self.hints[&k];
            for &dest in users {
                if fuel == 0 {
                    self.hints.clear();
                    return;
                }
                fuel -= 1;
                let next = self.hints.get(&dest).map_or(source, |h| h.merge(source));
                if self.hints.insert(dest, next) != Some(next) {
                    queue.push_back(dest);
                }
            }
        }
    }
    pub(super) fn refine(&self, key: Key, ty: &mut Type) {
        if let Some(&Hint::Known(t)) = self.hints.get(&key)
            && matches!(*ty,Type::Bits(w) if Some(w)==t.width())
        {
            *ty = t;
        }
    }

    pub(super) fn build(s: &Session<'_, '_>, root: Option<u64>, dispatch_only: bool) -> Self {
        let mut budget = if root.is_some() { 8192usize } else { 98304 };
        let mut pending: VecDeque<_> = match root {
            Some(a) => s.names.range(a..=a | 0x7ff).map(|(&a, _)| a).collect(),
            None => s.names.keys().copied().collect(),
        };
        let mut graphs = BTreeMap::new();
        let mut tried = BTreeSet::new();
        while let Some(a) = pending.pop_front() {
            if budget == 0 || root.is_some() && tried.len() >= 256 {
                break;
            }
            if !tried.insert(a) || s.is_import(a) {
                continue;
            }
            let limit = budget.min(512);
            let Ok(g) = s.decode_graph(a, limit, &BTreeMap::new(), false) else {
                continue;
            };
            budget = budget.saturating_sub(g.count().max(1));
            if g.count() >= limit || g.blocks.len() > 96 {
                continue;
            }
            if root.is_some() {
                pending.extend(
                    g.calls
                        .iter()
                        .filter_map(|c| c.target)
                        .filter(|t| s.names.contains_key(t)),
                );
            }
            graphs.insert(a, g);
        }
        let mut idx = Self {
            dispatch_only,
            ..Self::default()
        };
        let ctx = Context::default();
        // Leaf summaries first. Only revisit callers whose dependencies changed.
        let mut callers = BTreeMap::<_, BTreeSet<_>>::new();
        for (&a, g) in &graphs {
            for t in g.calls.iter().filter_map(|c| c.target) {
                callers.entry(t).or_default().insert(a);
            }
        }
        let mut dirty: BTreeSet<_> = graphs.keys().copied().collect();
        let mut facts = BTreeMap::new();
        for _ in 0..12 {
            if dirty.is_empty() {
                break;
            }
            let mut next = BTreeSet::new();
            for a in dirty {
                let g = &graphs[&a];
                let obs = flow::collect(s, g, &idx, &ctx, false, dispatch_only);
                let summary = obs.summary(g);
                if idx.summaries.insert(a, summary).unwrap_or_default() != summary
                    && let Some(users) = callers.get(&a)
                {
                    next.extend(users);
                }
                facts.insert(a, obs);
            }
            dirty = next;
        }
        // Discard unstable summaries and their dependants, keeping independent
        // parts of the program even if a long chain reaches the iteration cap.
        while let Some(a) = dirty.pop_first() {
            if idx.summaries.remove(&a).is_some() {
                facts.remove(&a);
                if let Some(users) = callers.get(&a) {
                    dirty.extend(users);
                }
            }
        }
        // A generic virtual wrapper may mutate its receiver. Recheck the
        // observed receiver alone before allowing a second dispatch to use it.
        let mut checked = BTreeSet::new();
        let mut fuel = 16384usize;
        for (&caller, obs) in &facts {
            for site in &graphs[&caller].calls {
                let Some(t) = site.target else { continue };
                let Some(&r) = obs
                    .calls
                    .get(&site.address)
                    .and_then(|c| c.receivers.get("x0"))
                else {
                    continue;
                };
                if !idx.summaries.contains_key(&t) {
                    continue;
                }
                let Some(g) = graphs.get(&t) else { continue };
                if !g.calls.iter().any(|c| c.target.is_none())
                    || !checked.insert((t, r))
                    || g.count() > fuel
                {
                    continue;
                }
                fuel -= g.count();
                let mut ctx = Context::default();
                ctx.receivers.insert("x0".into(), r);
                let proof = walk(s, g, &idx, &ctx);
                if proof.targets.len() == g.calls.iter().filter(|c| c.target.is_none()).count()
                    && proof.summary(g).preserves_tables
                {
                    idx.specialized.insert((t, r), proof.summary(g));
                }
            }
        }
        if dispatch_only {
            return idx;
        }
        let mut edges = BTreeMap::<Key, BTreeSet<Key>>::new();
        let mut tables = BTreeSet::new();
        for (_, obs) in facts {
            tables.extend(obs.tables);
            for (k, l) in obs.layouts {
                idx.layouts.entry(k).or_default().merge(&l);
            }
            for (dest, src) in obs.forwards {
                edges.entry(src).or_default().insert(dest);
            }
        }
        // Propagate callee requirements to the actual caller value. Different
        // callers can use different subtypes, so do not unify all their fields.
        let mut queue: VecDeque<_> = idx.layouts.keys().copied().collect();
        let mut fuel = 262144usize;
        while let Some(k) = queue.pop_front() {
            let Some(users) = edges.get(&k) else { continue };
            let src = idx.layouts[&k].clone();
            for &dest in users {
                if fuel == 0 {
                    idx.layouts.clear();
                    return idx;
                }
                fuel -= 1;
                let l = idx.layouts.entry(dest).or_default();
                let before = l.clone();
                l.merge(&src);
                if *l != before {
                    queue.push_back(dest);
                }
            }
        }
        idx.collect_children(s, &graphs, &edges);
        idx.propagate_types(s, &graphs, &edges);
        idx.group_methods(s, tables);
        idx
    }

    fn group_methods(&mut self, s: &Session<'_, '_>, tables: BTreeSet<u64>) {
        if tables.is_empty() && s.classes().is_empty() {
            return;
        }
        // Only RTTI-backed primary tables participate unconditionally.
        // Symbol-only tables still need evidence in this neighbourhood.
        self.primary = s
            .models
            .primary
            .get_or_init(|| Arc::new(Primary::build(s)))
            .clone();
        let named = &self.primary.named;
        let mut owners = BTreeMap::<u64, BTreeSet<u64>>::new();
        for t in tables {
            if self.primary.bases.contains_key(&t) || s.image.table_pointer(t).is_none() {
                continue;
            }
            if let Some(class) = named.get(&t) {
                visit_methods(s, t, class, None, |m| {
                    owners.entry(m).or_default().insert(t);
                });
            }
            self.classes.insert(
                t,
                (
                    named
                        .get(&t)
                        .cloned()
                        .unwrap_or_else(|| format!("object_{t:x}")),
                    Layout::default(),
                ),
            );
        }
        for (&a, summary) in &self.summaries {
            if let Some(t) = summary.installs {
                owners.entry(a).or_default().insert(t);
            }
        }
        let mut by_name = BTreeMap::<String, Vec<u64>>::new();
        for (&t, (name, _)) in &self.classes {
            by_name.entry(name.clone()).or_default().push(t);
        }
        let unique = |name: &str| match (
            by_name.get(name).map(Vec::as_slice),
            self.primary.by_name.get(name),
        ) {
            (Some([t]), None) | (None, Some(Some(t))) => Some(*t),
            _ => None,
        };
        for &a in self.summaries.keys() {
            let f = s.function(a);
            // An Itanium const-qualified method has an implicit receiver.
            // Plain namespace functions and static members do not. Require
            // a unique named primary table and accesses through x0 too.
            if f.symbol
                .as_deref()
                .is_some_and(|raw| raw.starts_with("__ZNK"))
                && let Some((class, _)) = f.name.rsplit_once("::")
                && let Some(t) = unique(class)
                && named.contains_key(&t)
                && self
                    .layouts
                    .get(&(a, 0))
                    .is_some_and(|l| !l.conflict && !l.fields.is_empty())
            {
                owners.entry(a).or_default().insert(t);
            }
            if let Some((class, _)) = f.name.rsplit_once("::~")
                && let Some(t) = unique(class)
            {
                owners.entry(a).or_default().insert(t);
            }
        }
        for (method, tables) in owners {
            let owner = reconcile(self.primary.methods.get(&method), &tables);
            self.methods.insert(method, owner);
            if let Some(t) = owner
                && let Some(class) = named.get(&t)
                && matches_owner(s, method, class)
            {
                self.receivers.insert(method);
            }
        }
        // Merge fields in the original method order. Only methods with a
        // local layout can change it, even when the owner is shared.
        for (&(method, n), layout) in &self.layouts {
            if n != 0 {
                continue;
            }
            let Some(t) = self.method(method) else {
                continue;
            };
            if let Some(name) = self.primary.active_name(t) {
                self.classes
                    .entry(t)
                    .or_insert_with(|| (name.to_owned(), Layout::default()));
            }
            if let Some((_, fields)) = self.classes.get_mut(&t) {
                fields.merge(layout);
            }
        }
    }
    fn method(&self, a: u64) -> Option<u64> {
        self.methods
            .get(&a)
            .or_else(|| self.primary.methods.get(&a))
            .copied()
            .flatten()
    }
    pub(super) fn record(&self, k: Key, ctx: Option<&Context>) -> Option<Record> {
        let (a, n) = k;
        let method = self.method(a);
        let table = if n == RESULT {
            match self.summaries.get(&a)?.returns {
                Some(Origin::Fresh(t)) => t,
                Some(Origin::Alias(0)) => method,
                _ => None,
            }
        } else {
            ctx.and_then(|c| c.receivers.get(Abi::Arm64.args()[n as usize]))
                .copied()
                .or(if n == 0 { method } else { None })
        };
        let mut layout = self.layouts.get(&k).cloned().unwrap_or_default();
        let name = table.and_then(|t| self.classes.get(&t)).map(|(name, l)| {
            layout.merge(l);
            name.as_str()
        });
        let name = name.or_else(|| table.and_then(|t| self.primary.active_name(t)));
        let receiver = if self.methods.contains_key(&a) {
            self.receivers.contains(&a)
        } else {
            method.is_some()
        };
        let mut record = layout.record(table, name, n == 0 && receiver && method == table)?;
        if let Some(bases) = table.and_then(|t| self.primary.bases.get(&t)) {
            record.bases.clone_from(bases);
        }
        Some(record)
    }
}

// A cached ambiguous owner must stay ambiguous even if this page supplies
// evidence for only one candidate.
fn reconcile(global: Option<&Option<u64>>, local: &BTreeSet<u64>) -> Option<u64> {
    let t = *local.first()?;
    (local.len() == 1 && global.is_none_or(|g| *g == Some(t))).then_some(t)
}

fn matches_owner(s: &Session<'_, '_>, method: u64, class: &str) -> bool {
    s.function(method)
        .name
        .rsplit_once("::")
        .is_some_and(|(n, _)| n == class)
}

fn visit_methods(
    s: &Session<'_, '_>,
    t: u64,
    class: &str,
    length: Option<u64>,
    mut visit: impl FnMut(u64),
) {
    for i in 0..length.unwrap_or(64) {
        let Some(method) = t.checked_add(8 * i).and_then(|p| s.image.table_pointer(p)) else {
            break;
        };
        if matches_owner(s, method, class) {
            visit(method);
        }
        // Only RTTI supplies a bound beyond an inherited entry.
        else if length.is_none() {
            break;
        }
    }
}

// Immutable for the lifetime of the input image. Local layouts, constructor
// evidence and inferred receiver types must never be stored here.
#[derive(Default)]
pub(super) struct Primary {
    named: BTreeMap<u64, String>,
    bases: BTreeMap<u64, Vec<BaseClass>>,
    active: BTreeSet<u64>,
    by_name: BTreeMap<String, Option<u64>>,
    methods: BTreeMap<u64, Option<u64>>,
}
impl Primary {
    fn active_name(&self, t: u64) -> Option<&str> {
        if !self.bases.contains_key(&t) {
            return None;
        }
        let name = self.named.get(&t)?;
        self.active.contains(&t).then_some(name.as_str())
    }
    fn build(s: &Session<'_, '_>) -> Self {
        let mut named: BTreeMap<u64, String> = s
            .image
            .symbols()
            .into_iter()
            .filter_map(|sym| {
                if !sym.name.starts_with("__ZTV") {
                    return None;
                }
                let text = display_symbol(&sym.name);
                let class = text.strip_prefix("{vtable(")?.strip_suffix(")}")?;
                if class.is_empty() || class.len() > 512 || class.chars().any(char::is_control) {
                    return None;
                }
                Some((sym.address.checked_add(16)?, class.to_owned()))
            })
            .collect();
        let mut lengths = BTreeMap::new();
        let mut bases = BTreeMap::new();
        for class in s.classes().values() {
            for table in &class.tables {
                if table.subobject_offset == 0 {
                    named.insert(table.address, class.name.clone());
                    lengths.insert(table.address, table.methods.len() as u64);
                    bases.insert(table.address, class.bases.clone());
                }
            }
        }
        let mut active = BTreeSet::new();
        let mut by_name = BTreeMap::new();
        let mut methods = BTreeMap::new();
        for (t, len) in lengths {
            if s.image.table_pointer(t).is_none() {
                continue;
            }
            active.insert(t);
            let class = &named[&t];
            by_name
                .entry(class.clone())
                .and_modify(|v| *v = None)
                .or_insert(Some(t));
            visit_methods(s, t, class, Some(len), |m| {
                methods
                    .entry(m)
                    .and_modify(|v| {
                        if *v != Some(t) {
                            *v = None
                        }
                    })
                    .or_insert(Some(t));
            });
        }
        Self {
            named,
            bases,
            active,
            by_name,
            methods,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ambiguous_method_never_becomes_unique_through_local_evidence() {
        let local = BTreeSet::from([10]);
        assert_eq!(reconcile(None, &local), Some(10));
        assert_eq!(reconcile(Some(&Some(10)), &local), Some(10));
        assert_eq!(reconcile(Some(&Some(20)), &local), None);
        assert_eq!(reconcile(Some(&None), &local), None);
        assert_eq!(reconcile(Some(&Some(10)), &BTreeSet::from([10, 20])), None);
    }

    #[test]
    fn conflicting_receiver_is_local_to_its_page() {
        let mut primary = Primary::default();
        primary.methods.insert(1, Some(10));
        let shared = Arc::new(primary);
        let mut first = Index {
            primary: shared.clone(),
            ..Default::default()
        };
        let second = Index {
            primary: shared,
            ..Default::default()
        };
        first.methods.insert(1, None);
        assert_eq!(first.method(1), None);
        assert_eq!(second.method(1), Some(10));
    }

    #[test]
    #[ignore = "requires UDA_TIMING_IMAGE with over 4096 functions"]
    fn dispatch_pages_match_full_inference() {
        let bytes = std::fs::read(std::env::var_os("UDA_TIMING_IMAGE").unwrap()).unwrap();
        let image = uda_core::Image::parse(&bytes).unwrap();
        let session = Session::new(&image).unwrap();
        let addresses: Vec<_> = session.functions().map(|f| f.address).collect();
        assert!(addresses.len() > 4096);
        let mut count = 0;
        for &address in addresses.iter().step_by(addresses.len() / 96) {
            let light = session.object_index(address, false);
            if !light.dispatch_only {
                continue;
            }
            let full = session.object_index(address, true);
            assert!(!full.dispatch_only);
            assert_eq!(light.summaries, full.summaries);
            assert_eq!(light.specialized, full.specialized);
            assert!(Arc::ptr_eq(&session.object_index(address, false), &full));
            count += 1;
        }
        assert!(count > 0);
        println!("{count} identical dispatch pages");
    }
}
