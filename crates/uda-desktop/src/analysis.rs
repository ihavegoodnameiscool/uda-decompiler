//! Separate interactive and indexing workers share one analysis session. A bounded channel applies backpressure and
//! dropping the document disconnects pending work, including idle requests.
use super::model::{Binary, Name, span};
use eframe::egui::Context;
use std::sync::atomic::{AtomicU64, Ordering};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use uda_analysis::{Flow, Session};
pub mod deep;
mod interactive;
use crate::semantic;
use interactive::{Cache, Job};

// Whole-document budgets. Check at function boundaries so the last graph
// is published in full. F5 remains available when indexing stops.
const MAX_FUNCTIONS: usize = 2_000_000;
const MAX_VISITS: usize = 100_000_000;
const MAX_REFERENCES: usize = 10_000_000;
const MAX_RANGES: usize = 12_000_000;

fn work_limit(visits: usize, references: usize, ranges: usize) -> Option<&'static str> {
    if references >= MAX_REFERENCES {
        Some("Reference limit reached")
    } else if visits >= MAX_VISITS {
        Some("Instruction limit reached")
    } else if ranges >= MAX_RANGES {
        Some("Block range limit reached")
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Link {
    pub from: u64,
    pub target: u64,
    pub function: u64,
    pub kind: &'static str,
}

// Both directions refer to the same records. Keep the common single-ID
// case inline, allocating lists only for addresses with several links.
enum Bucket {
    One(u32),
    Many(u32),
}

#[derive(Default)]
struct Direction {
    by_address: BTreeMap<u64, Bucket>,
    lists: Vec<Vec<u32>>,
}

impl Direction {
    fn ids(&self, address: u64) -> &[u32] {
        match self.by_address.get(&address) {
            None => &[],
            Some(Bucket::One(id)) => std::slice::from_ref(id),
            Some(Bucket::Many(i)) => &self.lists[*i as usize],
        }
    }
    fn push(&mut self, address: u64, id: u32) {
        self.by_address
            .entry(address)
            .and_modify(|bucket| match bucket {
                Bucket::One(first) => {
                    let slot = self.lists.len() as u32;
                    self.lists.push(vec![*first, id]);
                    *bucket = Bucket::Many(slot);
                }
                Bucket::Many(i) => self.lists[*i as usize].push(id),
            })
            .or_insert(Bucket::One(id));
    }
}

// Fixed-size chunks avoid copying a multi-million-record buffer as it grows.
const CHUNK: usize = 4096;
#[derive(Clone, Copy)]
pub struct Links<'a> {
    chunks: &'a [Vec<Link>],
    ids: &'a [u32],
}
impl<'a> Links<'a> {
    pub fn len(self) -> usize {
        self.ids.len()
    }
    fn lookup(self, id: u32) -> &'a Link {
        let i = id as usize;
        &self.chunks[i / CHUNK][i % CHUNK]
    }
    pub fn get(self, i: usize) -> Option<&'a Link> {
        self.ids.get(i).map(|&id| self.lookup(id))
    }
    pub fn iter(self) -> impl Iterator<Item = &'a Link> {
        self.ids.iter().map(move |&id| self.lookup(id))
    }
}

#[derive(Default)]
struct Batch {
    functions: Vec<Name>,
    ranges: Vec<(u64, u64, u64)>,
    links: Vec<Link>,
    checked: usize,
    pending: usize,
    gaps: usize,
}
#[derive(Clone)]
pub struct Forwarded {
    pub source: String,
    pub destination: String,
    pub target: u64,
    pub pc: u64,
}
#[derive(Clone)]
pub struct Code {
    pub forwarded: Vec<Forwarded>,
    pub inputs: Vec<uda_analysis::reconstruction::Input>,
    pub original: Option<String>,
    pub lines: Vec<String>,
    pub columns: usize,
    pub spans: Vec<Vec<crate::pseudocode::Span>>,
    pub calls: BTreeMap<usize, uda_analysis::Site>,
    pub literals: BTreeMap<usize, Vec<(String, u64)>>,
    pub warnings: Vec<String>,
    pub name: String,
    pub entry: u64,
    pub mode: String,
}
impl Code {
    fn from_report(report: uda_analysis::Decompilation) -> Self {
        Self::from_listing(&report, &report.pseudocode)
    }
    fn from_listing(report: &uda_analysis::Decompilation, listing: &str) -> Self {
        let entry = report.graph.function.address;
        // Several rendered lines can refer to the same instruction. Resolve
        // literals by incoming edge and keep the click targets on each line.

        let mut calls = BTreeMap::new();
        let mut literals = BTreeMap::new();
        for (line_no, line) in listing.lines().enumerate() {
            let Some((_, note)) = line
                .trim_end()
                .strip_suffix(" */")
                .and_then(|line| line.rsplit_once("/* "))
            else {
                continue;
            };
            let parse = |s: &str| u64::from_str_radix(s.strip_prefix("0x")?, 16).ok();
            let Some(pc) = note.split_whitespace().last().and_then(parse) else {
                continue;
            };
            let sites = &report.graph.calls;
            let Ok(idx) = sites.binary_search_by_key(&pc, |s| s.address) else {
                continue;
            };
            calls.insert(line_no, sites[idx].clone());
            let Ok(idx) = report.call_inputs.binary_search_by_key(&pc, |s| s.address) else {
                continue;
            };
            let site = &report.call_inputs[idx];
            let Some(args) = &site.arguments else {
                continue;
            };
            let pred = note
                .strip_prefix("via ")
                .and_then(|s| s.split_whitespace().next())
                .and_then(parse);
            let strings = args
                .iter()
                .filter_map(|a| site.literal_for(a, pred))
                .map(|s| (s.quoted(), s.address))
                .collect::<Vec<_>>();
            if !strings.is_empty() {
                literals.insert(line_no, strings);
            }
        }
        // Record only unmodified ABI inputs in known, complete direct calls.
        let mut forwarded = Vec::new();
        if let Some(program) = &report.ssa {
            for value in &program.values {
                let uda_analysis::ssa::Op::Call {
                    target: Some(target),
                    arguments,
                    partial: false,
                    indirect: None,
                    inferred: false,
                    ..
                } = &value.op
                else {
                    continue;
                };
                if *target == entry {
                    continue;
                }
                let Ok(index) = report
                    .call_inputs
                    .binary_search_by_key(&value.address, |s| s.address)
                else {
                    continue;
                };
                let site = &report.call_inputs[index];
                let Some(parameters) = site.arguments.as_deref() else {
                    continue;
                };
                if site.partial || arguments.len() < parameters.len() {
                    continue;
                }
                for (&id, arg) in arguments.iter().zip(parameters) {
                    if program.inputs.contains(&id)
                        && matches!(program.values[id].op, uda_analysis::ssa::Op::Input)
                        && forwarded.len() < 32
                    {
                        forwarded.push(Forwarded {
                            source: program.values[id].location.clone(),
                            destination: arg.register.into(),
                            target: *target,
                            pc: value.address,
                        });
                    }
                }
            }
        }
        Code {
            forwarded,
            inputs: report.input_evidence(),
            original: None,
            entry,
            calls,
            literals,
            mode: match report.rendering {
                uda_analysis::Rendering::Declaration => "Import",
                uda_analysis::Rendering::Ssa => "SSA",
                uda_analysis::Rendering::PartialSsa => "Partial SSA",
                uda_analysis::Rendering::FloatingSsa => "Floating SSA",
                uda_analysis::Rendering::Formula => "Formula",
                uda_analysis::Rendering::Registers => "Registers",
            }
            .into(),
            name: report.graph.function.name.clone(),
            spans: listing.lines().map(crate::pseudocode::highlight).collect(),
            columns: listing
                .lines()
                .chain(report.graph.warnings.iter().map(String::as_str))
                .map(|s| s.chars().count())
                .max()
                .unwrap_or(0),
            lines: listing.lines().map(str::to_owned).collect(),
            warnings: report.graph.warnings.clone(),
        }
    }
}
enum Update {
    Map(Arc<semantic::Map>),
    Batch(Batch),
    Done(Option<&'static str>, Vec<String>),
    Error(String),
}

#[derive(Default)]
pub struct Analysis {
    pub map: Option<Arc<semantic::Map>>,
    pub visit_revision: u64,
    pub opened: BTreeMap<u64, bool>,
    visit_path: Option<std::path::PathBuf>,
    bindings: Arc<uda_analysis::reconstruction::Bindings>,
    inspector: Option<mpsc::SyncSender<deep::Request>>,
    rx: Option<mpsc::Receiver<Update>>,
    tx: Option<mpsc::Sender<Job>>,
    generation: Arc<AtomicU64>,
    cache: Cache,
    results: Option<mpsc::Receiver<interactive::Reply>>,
    pub functions: Vec<Name>,
    names: BTreeMap<u64, usize>,
    ranges: BTreeMap<u64, (u64, u64)>,
    chunks: Vec<Vec<Link>>,
    incoming: Direction,
    outgoing: Direction,
    pub status: String,
    pub finished: bool,
    pub progress: f32,
    pub code: Option<Result<Arc<Code>, String>>,
    requested: Option<u64>,
    count: usize,
}
impl Analysis {
    pub fn start(&mut self, ctx: &Context, data: Arc<Binary>) {
        let path = semantic::cache_path(&data.borrow_dependent().info().sha256);
        self.visit_path = path.as_ref().map(|p| p.with_extension("visits"));
        let (tx, rx) = mpsc::sync_channel(8);
        let (inspector, jobs) = mpsc::sync_channel(2);
        self.inspector = Some(inspector);
        let (ask, requests) = mpsc::channel();
        let (publish, results) = mpsc::sync_channel(4);
        let generation = self.generation.clone();
        self.results = Some(results);
        self.tx = Some(ask);
        self.rx = Some(rx);
        self.status = "Discovering functions…".into();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let send = |u| {
                let ok = tx.send(u).is_ok();
                ctx.request_repaint();
                ok
            };
            let image = data.borrow_dependent();
            let session = match Session::new(image) {
                Ok(s) => s,
                Err(e) => {
                    send(Update::Error(e.to_string()));
                    return;
                }
            };
            std::thread::scope(|scope| {
                let interactive_ctx = ctx.clone();
                let worker = &session;
                let deep_ctx = ctx.clone();
                scope.spawn(move || deep::serve(worker, jobs, deep_ctx));
                scope.spawn(move || {
                    interactive::run(worker, requests, publish, generation, interactive_ctx)
                });
                let cached = path.as_deref().and_then(semantic::Map::read);
                let mut rows = if let Some(m) = cached {
                    if !send(Update::Map(Arc::new(m))) {
                        return;
                    }
                    None
                } else {
                    Some(Vec::new())
                };
                let mut seen: BTreeSet<_> = session
                    .functions()
                    .take(MAX_FUNCTIONS)
                    .map(|f| f.address)
                    .collect();
                let mut queue = VecDeque::new();
                let mut batch = Batch::default();
                let mut functions_clipped = false;
                let mut discovering = true;
                let mut functions = session.functions();
                let mut start = Instant::now();
                let mut visits = 0;
                let mut references = 0usize;
                let mut diagnostics = uda_analysis::diagnostics::Report::default();
                let mut dispatch = uda_analysis::DispatchIndex::default();
                let mut contextual = 0usize;
                let mut checked = 0;
                let mut owners = BTreeMap::new();
                loop {
                    if discovering {
                        for f in functions.by_ref().take(4096) {
                            if queue.len() >= MAX_FUNCTIONS {
                                functions_clipped = true;
                                break;
                            }
                            queue.push_back(f.address);
                            batch.functions.push(Name::new(f.address, f.name.clone()));
                        }
                        discovering = !functions_clipped && batch.functions.len() == 4096;
                        batch.pending = queue.len();
                        if !send(Update::Batch(std::mem::take(&mut batch))) {
                            return;
                        }
                        continue;
                    }
                    let limit = work_limit(visits, references, owners.len());
                    if queue.is_empty() || limit.is_some() {
                        let reason = if queue.is_empty() {
                            functions_clipped.then_some("Function limit reached")
                        } else {
                            limit
                        };
                        batch.checked = checked;
                        batch.gaps = diagnostics.incomplete;
                        batch.pending = queue.len();
                        let mut notes = diagnostics.graph_lines();
                        if contextual > 0 || dispatch.exhausted() {
                            notes.push(format!(
                                "{contextual} inferred dispatch references{}",
                                if dispatch.exhausted() {
                                    " (supplemental budget reached)"
                                } else {
                                    ""
                                }
                            ));
                        }
                        if !send(Update::Batch(std::mem::take(&mut batch))) {
                            return;
                        }
                        if let Some(rows) = rows.take() {
                            let m = Arc::new(semantic::Map::build(rows, reason.is_some()));
                            if !send(Update::Map(m.clone())) {
                                return;
                            }
                            if let Some(p) = path.as_deref()
                                && let Err(e) = m.save(p)
                            {
                                notes.push(format!("Program map cache: {e}"));
                            }
                        }
                        if !send(Update::Done(reason, notes)) {
                            return;
                        }
                        return;
                    }
                    let entry = queue.pop_front().unwrap();
                    checked += 1;
                    if let Ok(graph) = session.graph(entry) {
                        let first = batch.links.len();
                        session.observe_callers(&graph);
                        diagnostics.graph(&graph);
                        let mut link = |from, target, kind| {
                            references += 1;
                            batch.links.push(Link {
                                from,
                                target,
                                function: entry,
                                kind,
                            })
                        };
                        for b in &graph.blocks {
                            visits += b.instructions.len();
                            let end = b.instructions.last().unwrap().next;
                            owners.insert(b.address, (end, entry));
                            batch.ranges.push((b.address, end, entry));
                            for i in &b.instructions {
                                if let Flow::If(_, t) | Flow::Jump(t) = i.flow
                                    && image.code_bytes(t).is_ok()
                                {
                                    link(i.address, t, "Branch");
                                } else if matches!(i.flow, Flow::Switch(_)) {
                                    for &dest in &b.successors {
                                        link(i.address, dest, "Case");
                                    }
                                }
                            }
                        }
                        for s in graph.calls.iter() {
                            let Some(t) = s.target else {
                                continue;
                            };
                            if session.is_import(t) {
                                link(s.address, t, if s.tail { "Tail" } else { "Call" });
                                continue;
                            }
                            if image.code_bytes(t).is_err() {
                                continue;
                            }
                            link(
                                s.address,
                                t,
                                match (s.tail, s.inferred) {
                                    (true, true) => "Tail?",
                                    (true, false) => "Tail",
                                    (false, true) => "Call?",
                                    _ => "Call",
                                },
                            );
                            if !seen.contains(&t) {
                                if seen.len() >= MAX_FUNCTIONS {
                                    functions_clipped = true;
                                    continue;
                                }
                                seen.insert(t);
                                queue.push_back(t);
                                batch.functions.push(Name::new(t, session.function(t).name));
                            }
                        }
                        for (from, t) in session.data_references(&graph) {
                            if image
                                .info()
                                .sections
                                .iter()
                                .any(|s| !s.code && s.file_offset.is_some() && span(s, t).is_some())
                            {
                                link(from, t, "Data?");
                            }
                        }
                        for site in dispatch.observe(&session, &graph) {
                            contextual += 1;
                            if let Some(target) = site.target {
                                references += 1;
                                batch.links.push(Link {
                                    from: site.address,
                                    target,
                                    function: site.caller,
                                    kind: if site.tail { "Tail?" } else { "Call?" },
                                });
                            }
                        }
                        if let Some(rows) = &mut rows {
                            let mut row = semantic::Row::graph(&graph);
                            for link in &batch.links[first..] {
                                if link.function == entry {
                                    row.add(link, &session, &data);
                                }
                            }
                            rows.push(row);
                        }
                    } else {
                        if let Some(rows) = &mut rows {
                            rows.push(semantic::Row::failed(entry));
                        }
                        diagnostics.failed(entry);
                    }
                    if start.elapsed() > Duration::from_millis(60)
                        || batch.ranges.len() > 4096
                        || batch.links.len() > 4096
                    {
                        batch.checked = checked;
                        batch.pending = queue.len();
                        batch.gaps = diagnostics.incomplete;
                        if !send(Update::Batch(std::mem::take(&mut batch))) {
                            return;
                        }
                        start = Instant::now();
                    }
                }
            });
        });
    }
    fn visit(&mut self, entry: u64, partial: bool) {
        if self.opened.insert(entry, partial) == Some(partial) {
            return;
        }
        self.visit_revision = self.visit_revision.wrapping_add(1);
        if let Some(p) = &self.visit_path {
            use std::io::Write;
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(p)
            {
                let _ = writeln!(f, "{entry:x} {}", u8::from(partial));
            }
        }
    }
    pub fn bind(&mut self, bindings: &Arc<uda_analysis::reconstruction::Bindings>) {
        if Arc::ptr_eq(&self.bindings, bindings) {
            return;
        }
        if self.bindings != *bindings {
            self.generation.fetch_add(1, Ordering::Relaxed);
            self.cache = Cache::default();
            self.bindings = bindings.clone();
            if let Some(a) = self.requested.take() {
                self.request(a);
            }
        } else {
            self.bindings = bindings.clone();
        }
    }
    pub fn request(&mut self, address: u64) {
        if self.requested == Some(address) {
            return;
        }
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        self.requested = Some(address);
        let entry = self.function_at(address).map(|i| self.functions[i].address);
        self.code = self.cache.get(entry.unwrap_or(address)).map(Ok);
        if let Some(Ok(c)) = &self.code {
            self.visit(
                c.entry,
                !c.warnings.is_empty() || c.mode.contains("Partial"),
            );
        }
        if self.code.is_none()
            && !self.tx.as_ref().is_some_and(|tx| {
                tx.send(Job {
                    bindings: self.bindings.clone(),
                    address,
                    entry,
                    generation,
                })
                .is_ok()
            })
        {
            self.code = Some(Err("Analysis unavailable".into()));
        }
    }
    pub fn cancel(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.requested = None;
    }
    pub fn preview(&self, address: u64) -> Option<&Code> {
        self.cache.peek(address)
    }
    pub fn poll(
        &mut self,
        ctx: &Context,
        log: &mut Vec<String>,
        strings: &[uda_core::StringLiteral],
    ) {
        if let Some(results) = &self.results {
            for (address, generation, code) in results.try_iter().collect::<Vec<_>>() {
                if generation != self.generation.load(Ordering::Relaxed) {
                    continue;
                }
                if let Ok(c) = &code {
                    self.cache.insert(c.clone());
                }
                if self.requested == Some(address) {
                    if let Ok(c) = &code {
                        self.visit(
                            c.entry,
                            !c.warnings.is_empty() || c.mode.contains("Partial"),
                        );
                    }
                    self.code = Some(code);
                }
            }
        }
        let Some(rx) = &self.rx else { return };
        let start = Instant::now();
        loop {
            match rx.try_recv() {
                Ok(Update::Map(map)) => self.map = Some(map),
                Ok(Update::Batch(b)) => {
                    for f in b.functions {
                        self.names.insert(f.address, self.functions.len());
                        self.functions.push(f);
                    }
                    for (a, end, entry) in b.ranges {
                        self.ranges.insert(a, (end, entry));
                    }
                    for link in b.links {
                        if self
                            .outgoing(link.from)
                            .iter()
                            .any(|l| l.target == link.target && l.kind == link.kind)
                        {
                            continue;
                        }
                        let id = u32::try_from(self.count).expect("reference budget fits in u32");
                        if self.count.is_multiple_of(CHUNK) {
                            self.chunks.push(Vec::with_capacity(CHUNK));
                        }
                        self.chunks.last_mut().unwrap().push(link);
                        self.outgoing.push(link.from, id);
                        // Group interior references for display, retaining the exact
                        // target address for forward navigation and offsets.
                        let mut key = link.target;
                        if link.kind == "Data?"
                            && let Some(i) =
                                strings.partition_point(|s| s.address <= key).checked_sub(1)
                            && strings[i].contains(key)
                        {
                            key = strings[i].address;
                        }
                        self.incoming.push(key, id);
                        self.count += 1;
                    }
                    let total = b.checked + b.pending;
                    self.progress = b.checked as f32 / total.max(1) as f32;
                    self.status = format!(
                        "{} / {total} functions  ·  {} references  ·  {} incomplete",
                        b.checked, self.count, b.gaps
                    );
                }
                Ok(Update::Done(reason, lines)) => {
                    log.extend(lines);
                    self.finished = true;
                    // Caller evidence is now complete. Retire provisional previews.
                    self.generation.fetch_add(1, Ordering::Relaxed);
                    self.cache = Cache::default();
                    if let Some(a) = self.requested.take() {
                        self.request(a);
                    }
                    self.status = format!("{}   {}", reason.unwrap_or("Indexed"), self.status);
                    log.push(self.status.clone());
                    return;
                }
                Ok(Update::Error(e)) => {
                    self.status = e.clone();
                    self.finished = true;
                    log.push(e.clone());
                    self.code = Some(Err(e));
                    self.rx = None;
                    return;
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status = "Analysis stopped".into();
                    self.finished = true;
                    self.rx = None;
                    self.code = Some(Err(self.status.clone()));
                    return;
                }
            }
            if start.elapsed() > Duration::from_millis(2) {
                ctx.request_repaint();
                return;
            }
        }
    }
    pub fn reference_page(&self, start: usize) -> (usize, impl Iterator<Item = &Link>) {
        (
            self.count,
            (start..self.count)
                .take(96)
                .map(|i| &self.chunks[i / CHUNK][i % CHUNK]),
        )
    }
    pub fn function_at(&self, a: u64) -> Option<usize> {
        self.names
            .get(&a)
            .or_else(|| self.names.get(&owner(&self.ranges, a)?))
            .copied()
    }
    pub fn incoming(&self, a: u64) -> Links<'_> {
        Links {
            chunks: &self.chunks,
            ids: self.incoming.ids(a),
        }
    }
    pub fn outgoing(&self, a: u64) -> Links<'_> {
        Links {
            chunks: &self.chunks,
            ids: self.outgoing.ids(a),
        }
    }
}
fn owner(ranges: &BTreeMap<u64, (u64, u64)>, a: u64) -> Option<u64> {
    let (_, &(end, entry)) = ranges.range(..=a).next_back()?;
    (a < end).then_some(entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_images_can_pass_the_previous_limits() {
        assert_eq!(work_limit(8_000_000, 750_087, 1_000_000), None);
        assert_eq!(
            work_limit(MAX_VISITS, 0, 0),
            Some("Instruction limit reached")
        );
        assert_eq!(
            work_limit(0, MAX_REFERENCES + 87, 0),
            Some("Reference limit reached")
        );
        assert_eq!(
            work_limit(0, 0, MAX_RANGES),
            Some("Block range limit reached")
        );
        const { assert!(MAX_FUNCTIONS > 250_000) }
    }

    #[test]
    fn shared_links_survive_chunk_boundaries_and_deduplication() {
        let (tx, rx) = mpsc::sync_channel(1);
        let mut index = Analysis {
            rx: Some(rx),
            ..Default::default()
        };
        let ctx = Context::default();
        let mut log = Vec::new();
        for batch in 0..2 {
            let links = (0..CHUNK)
                .map(|i| Link {
                    from: (i + batch * (CHUNK - 1)) as u64,
                    target: 0x10000,
                    function: 0,
                    kind: "Call",
                })
                .collect();
            tx.send(Update::Batch(Batch {
                links,
                ..Default::default()
            }))
            .unwrap();
            index.poll(&ctx, &mut log, &[]);
        }
        let callers = index.incoming(0x10000);
        assert_eq!(callers.len(), 2 * CHUNK - 1);
        for (i, link) in callers.iter().enumerate() {
            assert_eq!(link.from, i as u64);
            assert!(std::ptr::eq(
                link,
                index.outgoing(link.from).get(0).unwrap()
            ));
        }
    }

    #[test]
    fn group_interior_references_without_changing_the_jump_destination() {
        let (tx, rx) = mpsc::sync_channel(1);
        let mut index = Analysis {
            rx: Some(rx),
            ..Default::default()
        };
        let link = Link {
            from: 8,
            target: 101,
            function: 8,
            kind: "Data?",
        };
        tx.send(Update::Batch(Batch {
            links: vec![
                link,
                link,
                Link {
                    target: 105,
                    ..link
                },
            ],
            ..Default::default()
        }))
        .unwrap();
        let strings = [uda_core::StringLiteral {
            address: 100,
            text: "hello".into(),
            wide: false,
        }];
        index.poll(&Context::default(), &mut vec![], &strings);
        assert_eq!(index.incoming(100).len(), 1);
        assert_eq!(index.incoming(100).get(0), Some(&link));
        assert_eq!(index.incoming(105).len(), 1);
        assert_eq!(index.outgoing(8).get(0).unwrap().target, 101);
        assert_eq!(index.count, 2);
    }

    // Exercise the same batches the desktop receives, without a large binary.
    #[test]
    #[ignore = "large desktop index memory and throughput check"]
    fn million_references() {
        stress_index(1_048_576);
    }

    #[test]
    #[ignore = "full desktop reference budget, requires over 1 GiB"]
    fn full_reference_budget() {
        stress_index(MAX_REFERENCES);
    }

    fn stress_index(total: usize) {
        let (tx, rx) = mpsc::sync_channel(1);
        let mut index = Analysis {
            rx: Some(rx),
            ..Default::default()
        };
        let ctx = Context::default();
        let mut log = Vec::new();
        let total = total as u64;
        for start in (0..total).step_by(CHUNK) {
            let links = (start..(start + CHUNK as u64).min(total))
                .map(|i| Link {
                    from: i * 4,
                    target: 0x1000000 + i * 4,
                    function: i / 8 * 32,
                    kind: "Branch",
                })
                .collect();
            tx.send(Update::Batch(Batch {
                links,
                ..Default::default()
            }))
            .unwrap();
            index.poll(&ctx, &mut log, &[]);
        }
        assert_eq!(index.count as u64, total);
        let last = (total - 1) * 4;
        assert_eq!(index.incoming(0x1000000 + last).get(0).unwrap().from, last);
        assert_eq!(
            index.outgoing(last).get(0).unwrap().target,
            0x1000000 + last
        );
    }

    #[test]
    #[ignore = "requires UDA_TIMING_IMAGE and UDA_TIMING_ADDRESS"]
    fn first_request_during_discovery() {
        let bytes = std::fs::read(std::env::var_os("UDA_TIMING_IMAGE").unwrap()).unwrap();
        let address =
            u64::from_str_radix(&std::env::var("UDA_TIMING_ADDRESS").unwrap(), 16).unwrap();
        let data = Binary::try_new(bytes, |bytes| uda_core::Image::parse(bytes)).unwrap();
        let mut index = Analysis::default();
        let ctx = Context::default();
        let mut log = Vec::new();
        let start = Instant::now();
        index.start(&ctx, Arc::new(data));
        index.request(address);
        while index.code.is_none() {
            index.poll(&ctx, &mut log, &[]);
            assert!(start.elapsed() < Duration::from_secs(60));
            if index.code.is_none() {
                std::thread::sleep(Duration::from_millis(16));
            }
        }
        let code = index.code.unwrap().unwrap();
        println!(
            "first result after {:?}, {} names, {} lines",
            start.elapsed(),
            index.functions.len(),
            code.lines.len()
        );
        assert_eq!(code.entry, address);
    }

    #[test]
    fn only_publish_latest_request_while_names_are_pending() {
        let (publish, results) = mpsc::sync_channel(2);
        let (send, rx) = mpsc::sync_channel(1);
        let mut index = Analysis {
            rx: Some(rx),
            results: Some(results),
            requested: Some(20),
            ..Default::default()
        };
        send.send(Update::Batch(Batch::default())).unwrap();
        publish.send((20, 99, Err("stale".into()))).unwrap();
        index.poll(&Context::default(), &mut vec![], &[]);
        assert!(index.code.is_none());
        publish.send((20, 0, Err("current".into()))).unwrap();
        index.poll(&Context::default(), &mut vec![], &[]);
        assert_eq!(index.code.unwrap().err().as_deref(), Some("current"));
    }
}
