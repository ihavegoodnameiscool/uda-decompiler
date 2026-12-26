//! Observed destinations are not a closed-world call graph. Keep the
//! indirect operand and attach candidates to its instruction only.
use super::*;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(crate) struct Cache {
    methods: std::sync::OnceLock<Candidates>,
    pages: Mutex<VecDeque<(u64, Arc<Candidates>)>>,
}

impl Cache {
    fn page(s: &Session, entry: u64) -> Option<u64> {
        (s.names.len() > 1024).then_some(entry & !0xfff)
    }

    // A page is limited by definition. Do not populate it for consumers
    // that require whole-image evidence and would discard every result.
    pub(crate) fn complete(&self, s: &Session, entry: u64) -> Option<Arc<Candidates>> {
        if Self::page(s, entry).is_some() {
            return None;
        }
        let index = self.for_function(s, entry);
        (!index.limited).then_some(index)
    }

    // A local page alone can miss conflicting implementations. Only pay
    // for a wider pass when a repeated virtual tail needs corroboration.
    pub(crate) fn methods(&self, s: &Session) -> Option<&Candidates> {
        if s.names.len() > 4096 {
            return None;
        }
        let index = self.methods.get_or_init(|| Candidates::build(s, None));
        (!index.limited).then_some(index)
    }

    pub(crate) fn for_function(&self, s: &Session, entry: u64) -> Arc<Candidates> {
        // On large images visit nearby callers only. Keep this work
        // independent of the user-facing reverse reference index.
        let page = Self::page(s, entry);
        let key = page.unwrap_or_default();
        let mut pages = self.pages.lock().unwrap();
        if let Some((_, index)) = pages.iter().find(|(p, _)| *p == key) {
            return index.clone();
        }
        drop(pages);
        let index = Arc::new(Candidates::build(s, page));
        pages = self.pages.lock().unwrap();
        pages.push_front((key, index.clone()));
        pages.truncate(16);
        index
    }
}

#[derive(Default)]
pub(crate) struct Candidates {
    pub(crate) limited: bool,
    pub(crate) receivers: BTreeMap<u64, BTreeSet<u64>>,
    sites: BTreeMap<(u64, u64), BTreeSet<u64>>,
    globals: BTreeMap<u64, BTreeSet<u64>>,
    getters: BTreeMap<u64, BTreeSet<u64>>,
}

enum Access {
    Get(u64),
    Set(u64),
}
// A tiny accessor consisting of address materialization and one load
// into the result or one store from the unchanged first argument.
fn accessor(g: &Graph) -> Option<Access> {
    let [b] = g.blocks.as_slice() else {
        return None;
    };
    let (ret, body) = b.instructions.split_last()?;
    if !matches!(ret.flow, Flow::Return) || body.len() > 4 || !g.warnings.is_empty() {
        return None;
    }
    let (op, setup) = body.split_last()?;
    if !matches!(op.flow, Flow::Next) {
        return None;
    }
    let mut regs = Facts::new();
    for i in setup {
        let [Effect::Set(r, 64, e)] = i.effects.as_slice() else {
            return None;
        };
        if !matches!(i.flow, Flow::Next) || r == "x0" {
            return None;
        }
        let addr = match e {
            Expr::Imm(n) => *n as u64,
            Expr::Binary("+", a, b) => {
                let (Expr::Reg(src, 64), Expr::Imm(k)) = (&**a, &**b) else {
                    return None;
                };
                regs.get(src)?.checked_add_signed(*k)?
            }
            _ => return None,
        };
        regs.insert(r.clone(), addr);
    }
    let (ptr, get) = match op.effects.as_slice() {
        [Effect::Set(r, 64, Expr::Unary(load, p))] if r == "x0" && load == "load64" => (&**p, true),
        [Effect::Store(64, p, Expr::Reg(r, 64))] if r == "x0" => (p, false),
        _ => return None,
    };
    let slot = regs
        .iter()
        .find_map(|(r, base)| base.checked_add_signed(frame::offset(ptr, r)?))?;
    (slot % 8 == 0).then_some(if get {
        Access::Get(slot)
    } else {
        Access::Set(slot)
    })
}

impl Candidates {
    fn build(s: &Session, page: Option<u64>) -> Self {
        let mut index = Self {
            limited: page.is_some(),
            ..Self::default()
        };
        let mut dispatch = DispatchIndex::default();
        if page.is_some() {
            dispatch.remaining = 4096;
        }
        let mut access = BTreeMap::new();
        let mut writes = BTreeMap::<u64, BTreeSet<u64>>::new();
        let mut fuel = if page.is_some() { 2048usize } else { 96000 };
        let lo = page.unwrap_or_default();
        let hi = page.map_or(u64::MAX, |p| p | 0xfff);
        for (_, f) in s.names.range(lo..=hi) {
            if fuel == 0 || dispatch.exhausted() {
                index.limited = true;
                break;
            }
            let Ok(g) = s.graph_limit(f.address, fuel.min(2048)) else {
                continue;
            };
            fuel = fuel.saturating_sub(g.count().max(1));
            if let Some(a) = accessor(&g) {
                access.insert(f.address, a);
            }
            for site in dispatch.observe(s, &g) {
                if let Some(t) = site.target {
                    index
                        .sites
                        .entry((site.caller, site.address))
                        .or_default()
                        .insert(t);
                }
            }
            if g.calls.is_empty() || page.is_some() {
                continue;
            }
            let mut incoming = s.incoming_facts(&g, false);
            for b in &g.blocks {
                let Some(mut facts) = incoming.remove(&b.address) else {
                    continue;
                };
                for i in &b.instructions {
                    if let Flow::Call(Some(t)) | Flow::Tail(t) = i.flow
                        && i.indirect.is_none()
                        && let Some(&a) = facts.get("x0")
                        && s.image.table_pointer(a).is_some()
                    {
                        writes.entry(t).or_default().insert(a);
                    }
                    transfer(s.image, s.abi, &mut facts, i);
                    for e in &i.effects {
                        if let Effect::Set(r, _, v) = e
                            && !render::pure(v)
                        {
                            facts.remove(r);
                        }
                    }
                }
            }
        }
        if !index.limited {
            for (entry, ctx) in dispatch.visited.keys() {
                if let Some(&table) = ctx.receivers.get("x0") {
                    index.receivers.entry(*entry).or_default().insert(table);
                }
            }
        }
        let mut globals = BTreeMap::<u64, BTreeSet<u64>>::new();
        for (setter, tables) in writes {
            if let Some(Access::Set(slot)) = access.get(&setter) {
                globals.entry(*slot).or_default().extend(tables);
            }
        }
        for (getter, a) in access {
            if let Access::Get(slot) = a
                && let Some(tables) = globals.get(&slot)
                && tables.len() <= 16
            {
                index.getters.insert(getter, tables.clone());
            }
        }
        globals.retain(|_, tables| tables.len() <= 16);
        index.globals = globals;
        index
    }

    pub(crate) fn at(&self, s: &Session, g: &Graph, site: &CallInputs) -> Vec<u64> {
        let mut targets = self
            .sites
            .get(&(g.function.address, site.address))
            .cloned()
            .unwrap_or_default();
        if let Some(load) = &site.callback_load
            && let [pc] = load.instructions.as_slice()
            && let Some(b) = g
                .blocks
                .partition_point(|b| b.address <= *pc)
                .checked_sub(1)
                .map(|n| &g.blocks[n])
            && let Ok(pos) = b.instructions.binary_search_by_key(pc, |i| i.address)
            && let [Effect::Set(_, 64, Expr::Unary(op, p))] = b.instructions[pos].effects.as_slice()
            && op == "load64"
            && let Some(base) = (0..=28)
                .map(|n| format!("x{n}"))
                .find(|r| frame::offset(p, r) == Some(load.offset as i64))
            && let Some(tables) = self.reaching_tables(g, b, pos, &base).or_else(|| {
                // An inlined getter still needs a proven global address and
                // an independently observed setter. Never read mutable bytes
                // from the file as though they were the current table.
                let [.., page, get] = &b.instructions[..pos] else {
                    return None;
                };
                let [Effect::Set(dst, 64, Expr::Unary(op, addr))] = get.effects.as_slice() else {
                    return None;
                };
                let [Effect::Set(r, 64, Expr::Imm(a))] = page.effects.as_slice() else {
                    return None;
                };
                if dst != &base
                    || op != "load64"
                    || !matches!(page.flow, Flow::Next)
                    || !matches!(get.flow, Flow::Next)
                {
                    return None;
                }
                self.globals
                    .get(&(*a as u64).checked_add_signed(frame::offset(addr, r)?)?)
                    .cloned()
            })
        {
            for table in tables {
                if let Some(target) = table
                    .checked_add(load.offset)
                    .and_then(|addr| s.image.table_pointer(addr))
                    && s.names.contains_key(&target)
                    && s.image.code_bytes(target).is_ok()
                {
                    targets.insert(target);
                }
            }
        }
        targets.into_iter().collect()
    }
}

// Follow a table base through saved-register copies, branch joins and
// loop back edges. A cycle cannot seed a table, and every entry path
// must terminate at an observed accessor before a clobber.
impl Candidates {
    fn reaching_tables(
        &self,
        g: &Graph,
        b: &Block,
        pos: usize,
        base: &str,
    ) -> Option<BTreeSet<u64>> {
        if self.getters.is_empty() || g.blocks.len() > 512 {
            return None;
        }
        let mut work = vec![(b, pos, base.to_string())];
        let mut seen = BTreeSet::new();
        let mut fuel = 1024usize;
        let mut tables = BTreeSet::new();
        'path: while let Some((block, end, mut r)) = work.pop() {
            if !seen.insert((block.address, end, r.clone())) {
                continue;
            }
            for i in block.instructions[..end].iter().rev() {
                fuel = fuel.checked_sub(1)?;
                if let Flow::Call(t) = i.flow {
                    if r == "x0" && i.indirect.is_none() {
                        tables.extend(self.getters.get(&t?)?);
                        if tables.len() > 16 {
                            return None;
                        }
                        continue 'path;
                    }
                    if !Abi::Arm64.preserved(&r) {
                        return None;
                    }
                }
                for e in i.effects.iter().rev() {
                    match e {
                        Effect::Set(dst, 64, Expr::Reg(src, 64)) if dst == &r => r = src.clone(),
                        Effect::Set(dst, ..) if dst == &r => return None,
                        Effect::Ordered(..) | Effect::Opaque => return None,
                        _ => {}
                    }
                }
            }
            if block.address == g.function.address || seen.len() > 64 {
                return None;
            }
            let mut any = false;
            for p in &g.blocks {
                if p.successors.contains(&block.address) {
                    any = true;
                    work.push((p, p.instructions.len(), r.clone()));
                }
            }
            if !any {
                return None;
            }
        }
        (!tables.is_empty()).then_some(tables)
    }
}
