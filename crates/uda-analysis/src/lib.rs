//! Native static function analysis. All addresses are preferred virtual addresses.
mod arguments;
mod arm;
mod c;
mod callers;
pub mod diagnostics;
mod formula;
mod fp;
mod frame;
mod imports;
mod ir;
pub use imports::KnownSignature;
mod objects;
mod ordered;
pub use objects::{BaseClass, Class, ClassTable, Field, Record, Subobject};
pub use ordered::{Access, Ordered};
mod parameter;
mod pointers;
pub use pointers::DispatchIndex;
pub mod reconstruction;
mod render;
mod results;
pub use results::ReturnConvention;
mod simd;
pub mod ssa;
mod stack_args;
mod structure;
mod tables;
mod termination;
pub use stack_args::StackArgument;
pub use tables::JumpTable;
mod arm32;
mod x86;
pub use arguments::{Argument, CallInputs, CallbackLoad, Source};
pub use ir::{Abi, ArmFlags, Effect, Expr, Flow, Inst};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use uda_core::Image;

#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("decompilation cancelled")]
    Cancelled,
    #[error(transparent)]
    Image(#[from] uda_core::Error),
    #[error("no function named {0}")]
    Missing(String),
    #[error("ambiguous name {0}, specify the virtual address")]
    Ambiguous(String),
    #[error("no decodable instruction at {0:#x}")]
    Invalid(u64),
    #[error("no static path to {0:#x} within the selected trace bounds")]
    NoPath(u64),
    #[error("function limit must be in 1..=1024")]
    Limit,
}
type Result<T> = std::result::Result<T, Error>;

/// Retain the original symbol for exact lookup, particularly for overloads.
/// Function arguments are rendered separately from the display name.
fn display_symbol(raw: &str) -> String {
    if let Ok(rust) = rustc_demangle::try_demangle(raw) {
        return format!("{rust:#}");
    }
    let name = if raw.starts_with("__Z") {
        &raw[1..]
    } else {
        raw
    };
    if name.starts_with("_Z")
        && name.len() <= 4096
        && let Ok(symbol) = cpp_demangle::Symbol::new_with_options(
            name.as_bytes(),
            &cpp_demangle::ParseOptions::default().recursion_limit(64),
        )
        && let Ok(text) = symbol.demangle_with_options(
            &cpp_demangle::DemangleOptions::default()
                .no_params()
                .no_return_type()
                .recursion_limit(64),
        )
        && !text.is_empty()
    {
        return text;
    }
    raw.to_owned()
}

#[derive(Debug, Serialize, Clone)]
pub struct Function {
    pub address: u64,
    pub name: String,
    pub symbol: Option<String>,
    pub size: u64,
    pub source: &'static str,
}
#[derive(Debug, Serialize, Clone)]
pub struct Site {
    pub caller: u64,
    pub address: u64,
    pub target: Option<u64>,
    pub tail: bool,
    pub inferred: bool,
    pub instruction: String,
}
#[derive(Debug, Serialize)]
pub struct Block {
    pub address: u64,
    pub instructions: Vec<Inst>,
    pub successors: Vec<u64>,
}
#[derive(Debug, Serialize)]
pub struct Graph {
    pub function: Function,
    pub blocks: Vec<Block>,
    pub calls: Vec<Site>,
    pub warnings: Vec<String>,
}
impl Graph {
    pub(crate) fn indirect_tail(&self, i: &Inst) -> bool {
        matches!(i.flow, Flow::Indirect)
            && self
                .calls
                .iter()
                .any(|c| c.address == i.address && c.tail && c.inferred && c.target.is_none())
    }
}
#[derive(Debug, Serialize)]
pub struct Decompilation {
    pub rendering: Rendering,
    pub ssa: Option<ssa::Ssa>,
    pub call_inputs: Vec<CallInputs>,
    pub abi: Abi,
    pub expression: Option<Expr>,
    pub graph: Graph,
    pub pseudocode: String,
    pub inputs: Vec<String>,
}
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
pub enum Rendering {
    Declaration,
    Ssa,
    /// SSA with explicitly incomplete call evidence.
    PartialSsa,
    /// Typed scalar FP SSA with its own lane and comparison model.
    FloatingSsa,
    Formula,
    Registers,
}
#[derive(Debug, Serialize)]
pub struct Trace {
    pub root: u64,
    pub callers: bool,
    pub nodes: Vec<Function>,
    pub edges: Vec<Site>,
    pub warnings: Vec<String>,
    pub indexed: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub code: Vec<FunctionCode>,
    #[serde(skip)]
    paths: DispatchPaths,
}
// Edges are displayed once, but the shortest-path filter must distinguish
// two calls through the same instruction with different receivers.
type EdgeKey = (u64, u64, Option<u64>);
impl Site {
    fn key(&self) -> EdgeKey {
        (self.caller, self.address, self.target)
    }
}
#[derive(Debug, Default)]
struct DispatchPaths {
    states: Vec<(u64, usize, objects::Context)>,
    steps: Vec<(usize, usize, EdgeKey)>,
    active: BTreeSet<usize>,
}
#[derive(Debug, Serialize)]
pub struct FunctionCode {
    pub call_inputs: Vec<CallInputs>,
    pub address: u64,
    pub pseudocode: String,
    pub warnings: Vec<String>,
}

pub struct Session<'i, 'a> {
    image: &'i Image<'a>,
    pub abi: Abi,
    names: BTreeMap<u64, Function>,
    imports: BTreeMap<u64, uda_core::Import>,
    callers: std::sync::RwLock<callers::Index>,
    caller_pass: std::sync::OnceLock<()>,
    candidates: pointers::candidates::Cache,
    models: objects::Cache,
    proven_nonreturn: std::sync::RwLock<BTreeSet<u64>>,
}

const MAX_INST: usize = 8192;
const MAX_TOTAL: usize = 2_000_000;
const MAX_INDEX: usize = 100_000;

impl<'i, 'a> Session<'i, 'a> {
    pub fn new(image: &'i Image<'a>) -> Result<Self> {
        let info = image.info();
        let abi = match (info.little_endian, info.architecture.as_str()) {
            (true, "Arm") => Abi::Aapcs32,
            (true, "I386") => Abi::I386,
            (true, "Aarch64") => Abi::Arm64,
            (true, "X86_64") if info.format == "Pe" => Abi::Win64,
            (true, "X86_64") => Abi::SysV,
            _ => return Err(uda_core::Error::UnsupportedCpu.into()),
        };
        let mut names = BTreeMap::new();
        for mut s in image.text_symbols() {
            if abi == Abi::Aapcs32 {
                s.address &= !1;
            }
            if !info.sections.iter().any(|sec| {
                sec.code
                    && s.address
                        .checked_sub(sec.address)
                        .is_some_and(|v| v < sec.size.min(sec.file_size))
            }) {
                continue;
            }
            let name = display_symbol(&s.name);
            names.entry(s.address).or_insert(Function {
                address: s.address,
                name,
                symbol: Some(s.name),
                size: s.size,
                source: "symbol",
            });
        }
        if let Some(mut address) = info.entry {
            if abi == Abi::Aapcs32 {
                address &= !1;
            }
            names.entry(address).or_insert(Function {
                address,
                name: format!("entry_{address:x}"),
                symbol: None,
                size: 0,
                source: "entry",
            });
        }
        for address in image.function_starts()? {
            names.entry(address).or_insert_with(|| Function {
                address,
                name: format!("sub_{address:x}"),
                symbol: None,
                size: 0,
                source: "linker",
            });
        }
        // Prefer explicit symbol extents. Avoid splitting known functions
        // at interior unwind fragments.
        let mut covered_until = 0;
        for (address, size) in image.unwind_ranges() {
            if let Some((_, f)) = names.range(..=address).next_back()
                && f.address < address
            {
                covered_until = covered_until.max(f.address.saturating_add(f.size));
            }
            if address < covered_until {
                continue;
            }
            let f = names.entry(address).or_insert_with(|| Function {
                address,
                name: format!("sub_{address:x}"),
                symbol: None,
                size,
                source: "unwind",
            });
            if f.size == 0 {
                f.size = size
            }
            covered_until = covered_until.max(address.saturating_add(f.size));
        }
        // Stubs are call destinations, not additional function bodies.
        let imports = image
            .stub_imports()
            .unwrap_or_default()
            .into_iter()
            .filter(|i| !names.contains_key(&i.address))
            .map(|i| (i.address, i))
            .collect();
        Ok(Self {
            image,
            abi,
            names,
            imports,
            callers: Default::default(),
            caller_pass: Default::default(),
            candidates: Default::default(),
            models: Default::default(),
            proven_nonreturn: Default::default(),
        })
    }
    /// Closest known entry at or below a virtual address. The caller
    /// must verify block ownership before using a non-exact match.
    pub fn previous_entry(&self, address: u64) -> Option<u64> {
        self.names.range(..=address).next_back().map(|(&a, _)| a)
    }
    pub fn functions(&self) -> impl Iterator<Item = &Function> {
        self.names.values()
    }
    pub fn resolve(&self, selector: Option<&str>) -> Result<u64> {
        let Some(s) = selector else {
            return self
                .image
                .info()
                .entry
                .ok_or(uda_core::Error::NoEntry.into());
        };
        if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
            return u64::from_str_radix(hex, 16).map_err(|_| Error::Missing(s.into()));
        }
        if let Ok(a) = s.parse() {
            return Ok(a);
        }
        for exact in [true, false] {
            let mut found = self.functions().filter(|f| {
                if exact {
                    f.name == s || f.symbol.as_deref() == Some(s)
                } else {
                    f.name.rsplit("::").next() == Some(s) || f.name.strip_prefix('_') == Some(s)
                }
            });
            if let Some(f) = found.next() {
                if found.next().is_some() {
                    return Err(Error::Ambiguous(s.into()));
                }
                return Ok(f.address);
            }
        }
        let mut stubs = self
            .imports
            .values()
            .filter(|i| i.name == s || i.name.strip_prefix('_') == Some(s));
        if let Some(stub) = stubs.next() {
            if stubs.next().is_some() {
                return Err(Error::Ambiguous(s.into()));
            }
            return Ok(stub.address);
        }
        Err(Error::Missing(s.into()))
    }
    pub fn is_import(&self, address: u64) -> bool {
        self.imports.contains_key(&address)
    }
    pub fn function(&self, address: u64) -> Function {
        if let Some(i) = self.imports.get(&address) {
            return Function {
                address,
                name: self
                    .known_signature(address)
                    .map(|s| s.display_name().to_owned())
                    .unwrap_or_else(|| i.name.strip_prefix('_').unwrap_or(&i.name).to_owned()),
                symbol: Some(i.name.clone()),
                size: i.size,
                source: "import",
            };
        }
        self.names
            .get(&address)
            .cloned()
            .unwrap_or_else(|| Function {
                address,
                name: format!("sub_{address:x}"),
                symbol: None,
                size: 0,
                source: "address",
            })
    }
    pub fn graph(&self, entry: u64) -> Result<Graph> {
        self.graph_limit(entry, MAX_INST)
    }
    fn graph_limit(&self, entry: u64, budget: usize) -> Result<Graph> {
        let entry = if self.abi == Abi::Aapcs32 {
            entry & !1
        } else {
            entry
        };
        let mut g = self.decode_graph(entry, budget, &BTreeMap::new(), true)?;
        if self.abi == Abi::Arm64
            && g.warnings
                .iter()
                .any(|w| w.starts_with("unresolved indirect"))
            && (g.calls.iter().any(|s| s.target.is_some())
                || g.blocks
                    .iter()
                    .flat_map(|b| &b.instructions)
                    .flat_map(|i| &i.effects)
                    .any(|e| matches!(e, Effect::Store(64, _, _))))
        {
            self.specialize(&mut g, &objects::Context::default());
        }
        Ok(g)
    }
    fn decode_graph(
        &self,
        entry: u64,
        budget: usize,
        tables: &BTreeMap<u64, tables::Transfer>,
        refine: bool,
    ) -> Result<Graph> {
        let bytes = self.image.code_bytes(entry)?;
        if self.abi == Abi::Arm64 && !entry.is_multiple_of(4) {
            return Err(uda_core::Error::Alignment.into());
        }
        let function = self.function(entry);
        let section_end = entry.saturating_add(bytes.len() as u64);
        let end = if function.size > 0 {
            entry.saturating_add(function.size).min(section_end)
        } else {
            self.names
                .range((std::ops::Bound::Excluded(entry), std::ops::Bound::Unbounded))
                .next()
                .map_or(section_end, |(&a, _)| a.min(section_end))
        };
        let bytes = &bytes[..(end - entry) as usize];
        let mut graph = Graph {
            function,
            blocks: vec![],
            calls: vec![],
            warnings: vec![],
        };
        let thumb = self.abi == Abi::Aapcs32 && self.image.thumb_at(entry);
        let mut predicates = BTreeMap::new();
        let mut proof_fuel = budget.min(4096);
        let mut interior_fuel = budget.min(2048);
        let mut join_fuel = budget.min(2048);
        let mut pending = VecDeque::from([entry]);
        let mut leaders = BTreeSet::from([entry]);
        let mut code: BTreeMap<u64, Inst> = BTreeMap::new();
        let mut seen = BTreeSet::new();
        while let Some(pc) = pending.pop_front() {
            if !seen.insert(pc) {
                continue;
            }
            if code.len() >= budget {
                graph
                    .warnings
                    .push(format!("instruction budget reached at {pc:#x}"));
                break;
            }
            if !(entry..end).contains(&pc) {
                graph.warnings.push(format!(
                    "control leaves estimated function range at {pc:#x}"
                ));
                continue;
            }
            let data = &bytes[(pc - entry) as usize..];
            let decoded = if self.abi == Abi::Aapcs32 {
                arm32::decode(data, pc, thumb, &mut predicates)
            } else if self.abi == Abi::Arm64 {
                arm::decode(data, pc)
            } else {
                x86::decode(data, pc, if self.abi == Abi::I386 { 32 } else { 64 })
            };
            let Some(mut ins) = decoded else {
                if pc == entry {
                    return Err(Error::Invalid(pc));
                }
                graph
                    .warnings
                    .push(format!("invalid or truncated instruction at {pc:#x}"));
                continue;
            };
            if code
                .range(..pc)
                .next_back()
                .is_some_and(|(_, i)| i.next > pc)
                || code.range(pc..ins.next).next().is_some()
            {
                graph
                    .warnings
                    .push(format!("overlapping instruction at {pc:#x}"));
                continue;
            }
            if let Flow::Jump(dest) = ins.flow
                && !(entry..end).contains(&dest)
            {
                ins.flow = Flow::Tail(dest);
                if !self.names.contains_key(&dest) && !self.imports.contains_key(&dest) {
                    graph
                        .warnings
                        .push(format!("possible tail transfer at {pc:#x} to {dest:#x}"));
                }
            }
            if matches!(ins.flow, Flow::Indirect)
                && let Some(table) = tables.get(&pc)
            {
                ins.flow = table.flow();
            }
            match &ins.flow {
                Flow::Switch(table) => {
                    leaders.extend(&table.targets);
                    pending.extend(&table.targets);
                }
                Flow::Call(_) | Flow::Tail(_) => {
                    let target = match ins.flow {
                        Flow::Call(t) => t,
                        Flow::Tail(t) => Some(t),
                        _ => unreachable!(),
                    };
                    let tail = matches!(ins.flow, Flow::Tail(_));
                    graph.calls.push(Site {
                        caller: entry,
                        address: pc,
                        target,
                        tail,
                        inferred: false,
                        instruction: ins.text.clone(),
                    });

                    ins.no_return = target.is_some_and(|t| self.no_return(t));
                    // An unwind boundary is only a hint. Require a complete
                    // proof through all callee paths to a known terminal.
                    if refine
                        && self.abi == Abi::SysV
                        && !ins.no_return
                        && !tail
                        && ins.indirect.is_none()
                        && let Some(t) = target
                        && t != entry
                        && self.names.get(&t).is_some_and(|f| f.size > 0)
                        && (if ins.next == end {
                            self.terminal_chain(t, &mut proof_fuel)
                        } else {
                            end.saturating_sub(ins.next) <= 128
                                && self.terminal_chain(t, &mut interior_fuel)
                        })
                    {
                        ins.no_return = true;
                        ins.inferred_no_return = true;
                    }
                    if refine
                        && !ins.no_return
                        && self.abi == Abi::Arm64
                        && ins.indirect.is_none()
                        && let Some(t) = target
                        && self.names.contains_key(&t)
                    {
                        // Prefer explicit terminal sites over nearby cold calls.
                        let next = (ins.next - entry) as usize;
                        let trap = bytes.get(next..next + 4).is_some_and(|v| {
                            let word = u32::from_le_bytes(v.try_into().unwrap());
                            word & 0xffe0001f == 0xd4200000
                        });
                        // A branch can skip a nonreturning call and join
                        // directly at a final call. Check that edge separately.
                        let shared_exit = ins.next.checked_add(4) == Some(end)
                            && leaders.contains(&ins.next)
                            && bytes.get(next..next + 4).is_some_and(|v| {
                                u32::from_le_bytes(v.try_into().unwrap()) >> 26 == 0b100101
                            });
                        // Cold failure blocks are often adjacent, with a
                        // different branch into each. Only suppress fallthrough
                        // when the entire destination chain proves termination.
                        // A separate budget preserves the final-exit checks.
                        let terminal = if tail || ins.next == end || trap || shared_exit {
                            self.terminal_chain(t, &mut proof_fuel)
                        } else {
                            end.saturating_sub(ins.next) <= 256
                                && t != entry
                                && self.terminal_chain(t, &mut interior_fuel)
                        };
                        if terminal {
                            ins.no_return = true;
                            ins.inferred_no_return = true;
                        }
                    }
                    if !tail && !ins.no_return {
                        pending.push_back(ins.next);
                    }
                }
                Flow::Next => pending.push_back(ins.next),
                Flow::Jump(t) => {
                    leaders.insert(*t);
                    pending.push_back(*t);
                }
                Flow::If(_, t) => {
                    leaders.extend([*t, ins.next]);
                    pending.extend([ins.next, *t]);
                }
                Flow::Indirect => {} // Classified after register propagation.
                Flow::Stop => graph.warnings.push(format!("control stops at {pc:#x}")),
                Flow::Return => {}
            }
            code.insert(pc, ins);
        }
        // Branch targets may be discovered after their predecessors.
        // Resolve shared continuations once all leaders are known. The
        // other incoming edge keeps the continuation reachable.
        if refine && self.abi == Abi::Arm64 {
            let mut joins = BTreeSet::new();
            for ins in code.values().rev() {
                if let Flow::Call(Some(t)) = ins.flow
                    && !ins.no_return
                    && ins.indirect.is_none()
                    && t != entry
                    && leaders.contains(&ins.next)
                    && end.saturating_sub(ins.next) > 256
                    && self.names.contains_key(&t)
                    && self.terminal_chain(t, &mut join_fuel)
                {
                    joins.insert(ins.address);
                }
            }
            if !joins.is_empty() {
                // A back edge alone is not an independent route. Walk
                // without any proposed fallthrough before accepting one.
                let mut reached = BTreeSet::new();
                let mut todo = vec![entry];
                while let Some(pc) = todo.pop() {
                    if !reached.insert(pc) || joins.contains(&pc) {
                        continue;
                    }
                    let Some(i) = code.get(&pc) else { continue };
                    match &i.flow {
                        Flow::Next | Flow::Call(_) if !i.no_return => todo.push(i.next),
                        Flow::If(_, t) => todo.extend([i.next, *t]),
                        Flow::Jump(t) => todo.push(*t),
                        Flow::Switch(t) => todo.extend(&t.targets),
                        _ => {}
                    }
                }
                for pc in joins {
                    if let Some(i) = code.get_mut(&pc)
                        && reached.contains(&i.next)
                    {
                        i.no_return = true;
                        i.inferred_no_return = true;
                    }
                }
            }
        }
        graph.calls.sort_by_key(|s| s.address);
        for (pc, ins) in code {
            if leaders.contains(&pc)
                || graph
                    .blocks
                    .last()
                    .is_none_or(|b| b.successors.as_slice() != [pc])
            {
                graph.blocks.push(Block {
                    address: pc,
                    instructions: vec![],
                    successors: vec![],
                });
            }
            let b = graph.blocks.last_mut().unwrap();
            b.successors = match ins.flow {
                Flow::Next | Flow::Call(_) if !ins.no_return => vec![ins.next],
                Flow::If(_, t) => vec![t, ins.next],
                Flow::Jump(t) => vec![t],
                Flow::Switch(ref t) => t
                    .targets
                    .iter()
                    .copied()
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect(),
                _ => vec![],
            };
            b.instructions.push(ins);
        }
        self.pointers(&mut graph, end);
        if refine
            && tables.is_empty()
            && self.abi == Abi::Arm64
            && graph
                .warnings
                .iter()
                .any(|w| w.starts_with("unresolved indirect branch"))
        {
            // A case may expose an additional dispatch. Every expansion
            // must prove *all* earlier transfers against its new predecessors.
            let mut candidates = self.transfers(&graph, end);
            let mut proven = None;
            for _ in 0..4 {
                if candidates.is_empty() {
                    break;
                }
                let expanded = self.decode_graph(entry, budget, &candidates, true)?;
                let checked = self.transfers(&expanded, end);
                if expanded.warnings.iter().any(|w| {
                    w.starts_with("instruction budget")
                        || w.starts_with("invalid or truncated")
                        || w.starts_with("overlapping instruction")
                }) || !candidates.iter().all(|(pc, t)| {
                    checked.get(pc) == Some(t)
                        && t.destinations().iter().all(|dest| {
                            expanded
                                .blocks
                                .binary_search_by_key(dest, |b| b.address)
                                .is_ok()
                        })
                }) {
                    // A later destination can invalidate even the first
                    // address proof. Keep the original unresolved graph.
                    return Ok(graph);
                }
                proven = Some(expanded);
                if candidates.len() == checked.len() {
                    break;
                }
                candidates = checked;
            }
            if let Some(expanded) = proven {
                return Ok(expanded);
            }
        }
        Ok(graph)
    }
    /// Specialize only when one incoming context remains. In a combined
    /// view retain the generic body instead of choosing a favourite target.
    pub fn decompile_in_trace(&self, trace: &Trace, address: u64) -> Result<Decompilation> {
        let mut contexts = trace
            .paths
            .active
            .iter()
            .map(|&k| &trace.paths.states[k])
            .filter(|s| s.0 == address);
        let args = contexts
            .next()
            .map(|s| &s.2)
            .filter(|_| contexts.next().is_none());
        self.decompile_in(address, args)
    }

    /// Expand only the selected subgraph. A failed leaf must not discard the
    /// trace or the pseudocode already available for its callers.
    pub fn include_code(&self, trace: &mut Trace) {
        trace.code.clear();
        for function in &trace.nodes {
            let address = function.address;
            match self.decompile_in_trace(trace, address) {
                Ok(d) => trace.code.push(FunctionCode {
                    call_inputs: d.call_inputs,
                    address,
                    pseudocode: d.pseudocode,
                    warnings: d.graph.warnings,
                }),
                Err(e) => trace
                    .warnings
                    .push(format!("cannot decompile {address:#x}: {e}")),
            }
        }
    }
    /// Breadth-first traversal keeps shortest depths and every individual call site.
    pub fn trace(&self, root: u64, depth: usize, limit: usize, callers: bool) -> Result<Trace> {
        if !(1..=1024).contains(&limit) {
            return Err(Error::Limit);
        }
        if !self.is_import(root) {
            self.image.code_bytes(root)?;
        }
        if self.abi == Abi::Arm64 && !root.is_multiple_of(4) {
            return Err(uda_core::Error::Alignment.into());
        }
        let mut trace = Trace {
            root,
            callers,
            nodes: vec![],
            edges: vec![],
            warnings: vec![],
            indexed: 0,
            code: vec![],
            paths: Default::default(),
        };
        let mut reverse: BTreeMap<u64, Vec<Site>> = BTreeMap::new();
        let mut remaining = MAX_TOTAL;
        let mut concrete = BTreeMap::new();
        let mut contextual = BTreeSet::new();
        if callers {
            let mut seeds: VecDeque<_> = self.names.keys().copied().collect();
            let mut known: BTreeSet<_> = self.names.keys().copied().collect();
            let mut gaps = 0;
            let mut dispatch = DispatchIndex::default();
            while let Some(addr) = seeds.pop_front() {
                if remaining == 0 || trace.indexed >= MAX_INDEX {
                    trace.warnings.push("caller index budget reached".into());
                    break;
                }
                trace.indexed += 1;
                let Ok(g) = self.graph_limit(addr, remaining.min(MAX_INST)) else {
                    gaps += 1;
                    continue;
                };
                remaining -= g.count();
                if !g.warnings.is_empty() {
                    gaps += 1;
                }
                // The reverse index reports possible callers. Only seed
                // the selected method with contextual edges, not unrelated
                // implementations higher in the chain.
                for site in dispatch.observe(self, &g) {
                    if site.target == Some(root) {
                        contextual.insert((site.caller, site.address));
                        reverse.entry(root).or_default().push(site);
                    }
                }
                if concrete.len() < 32768 {
                    concrete.extend(self.dispatch_args(&g, &Default::default()));
                }
                for site in g.calls {
                    if let Some(t) = site.target {
                        if self.image.code_bytes(t).is_ok() && known.insert(t) {
                            seeds.push_back(t);
                        }
                        reverse.entry(t).or_default().push(site);
                    }
                }
            }
            if dispatch.exhausted() {
                trace
                    .warnings
                    .push("dispatch indexing budget reached".into());
            }
            if gaps > 0 {
                trace.warnings.push(format!(
                    "{gaps} indexed candidates had incomplete flow or could not be decoded"
                ));
            }
        }
        let mut validation = 65536;
        let mut queue = VecDeque::from([0usize]);
        let mut emitted = BTreeSet::new();
        let mut examined = BTreeSet::new();
        let mut variants = BTreeMap::<u64, BTreeMap<objects::Context, usize>>::new();
        variants
            .entry(root)
            .or_default()
            .insert(Default::default(), 0);
        trace.paths.states.push((root, 0, Default::default()));
        trace.nodes.push(self.function(root));
        while let Some(from) = queue.pop_front() {
            let (addr, level, args) = trace.paths.states[from].clone();
            let mut outgoing = BTreeMap::new();
            if level == depth || (!callers && self.is_import(addr)) {
                continue;
            }
            let sites = if callers {
                reverse.remove(&addr).unwrap_or_default()
            } else {
                if remaining == 0 {
                    trace
                        .warnings
                        .push("trace instruction budget reached".into());
                    break;
                }
                match self.graph_limit(addr, remaining.min(MAX_INST)) {
                    Ok(mut g) => {
                        remaining -= g.count();
                        self.specialize(&mut g, &args);
                        outgoing = self.dispatch_args(&g, &args);
                        trace.indexed += usize::from(examined.insert(addr));
                        trace.warnings.extend(g.warnings);
                        g.calls
                    }
                    Err(e) if addr == root => return Err(e),
                    Err(e) => {
                        trace.warnings.push(e.to_string());
                        continue;
                    }
                }
            };
            for site in sites {
                // An inferred reverse edge must not pull in a different
                // receiver that demonstrably calls another method.
                if callers
                    && !contextual.is_empty()
                    && level > 0
                    && let Some(seed) = concrete.get(&site.address)
                    && self.conflicting_dispatch(addr, seed, root, &contextual, &mut validation)
                {
                    continue;
                }
                let dest = if callers {
                    Some(site.caller)
                } else {
                    site.target
                };
                if let Some(t) = dest
                    && !variants.contains_key(&t)
                {
                    if variants.len() < limit {
                        trace.nodes.push(self.function(t));
                    } else {
                        if trace
                            .warnings
                            .last()
                            .is_none_or(|m| m != "function limit reached")
                        {
                            trace.warnings.push("function limit reached".into());
                        }
                        continue;
                    }
                }
                if let Some(t) = dest {
                    let mut next = outgoing.remove(&site.address).unwrap_or_default();
                    let contexts = variants.entry(t).or_default();
                    if contexts.len() >= 8 && !contexts.contains_key(&next) {
                        if !contexts.contains_key(&objects::Context::default()) {
                            trace
                                .warnings
                                .push(format!("dispatch context limit at {t:#x}"));
                        }
                        next.clear();
                    }
                    let to = *contexts.entry(next.clone()).or_insert_with(|| {
                        let id = trace.paths.states.len();
                        trace.paths.states.push((t, level + 1, next));
                        queue.push_back(id);
                        id
                    });
                    trace.paths.steps.push((from, to, site.key()));
                }
                if emitted.insert(site.key()) {
                    trace.edges.push(site);
                }
            }
        }
        let mut unique = BTreeSet::new();
        trace.warnings.retain(|s| unique.insert(s.clone()));
        trace.paths.active.extend(0..trace.paths.states.len());
        Ok(trace)
    }
}
impl Graph {
    fn count(&self) -> usize {
        self.blocks.iter().map(|b| b.instructions.len()).sum()
    }
}

impl Trace {
    /// Retain every call site on a shortest path, including parallel calls
    /// between the same pair of functions. Traversal order is breadth-first.
    pub fn restrict_to(&mut self, target: u64) -> Result<()> {
        let states = &self.paths.states;
        let distance = self
            .paths
            .active
            .iter()
            .filter_map(|&id| (states[id].0 == target).then_some(states[id].1))
            .min()
            .ok_or(Error::NoPath(target))?;
        let mut keep: BTreeSet<_> = self
            .paths
            .active
            .iter()
            .copied()
            .filter(|&id| states[id].0 == target && states[id].1 == distance)
            .collect();
        let mut edges = BTreeSet::new();
        for &(from, to, key) in self.paths.steps.iter().rev() {
            if self.paths.active.contains(&from)
                && keep.contains(&to)
                && states[from].1 + 1 == states[to].1
            {
                edges.insert(key);
                keep.insert(from);
            }
        }
        let addresses: BTreeSet<_> = keep.iter().map(|&id| states[id].0).collect();
        self.paths.active = keep;
        self.edges.retain(|e| edges.contains(&e.key()));
        self.nodes.retain(|f| addresses.contains(&f.address));
        self.code.retain(|f| addresses.contains(&f.address));
        Ok(())
    }
}

impl Decompilation {
    /// Versioned values before lowering joins into parallel edge copies.
    pub fn ssa_listing(&self) -> Option<String> {
        if self.rendering == Rendering::FloatingSsa {
            return fp::propagate::listing(&self.graph, self.abi);
        }
        self.ssa.as_ref().map(|program| program.listing())
    }

    /// Parameter types backed by machine uses, keyed by incoming register.
    pub fn parameter_types(&self) -> BTreeMap<String, String> {
        parameter::infer(&self.graph, self.abi, &self.call_inputs)
    }
}

impl Decompilation {
    /// Add type evidence to the register listing without renaming the inputs.
    pub fn typed_listing(&self) -> String {
        let Some((header, body)) = self.pseudocode.split_once('\n') else {
            return self.pseudocode.clone();
        };
        let Some((prefix, args)) = header.strip_suffix(") {").and_then(|h| h.split_once('('))
        else {
            return self.pseudocode.clone();
        };
        let types = self.parameter_types();
        let params = args
            .split(", ")
            .map(|param| {
                let (old, name) = param.split_once(' ').unwrap_or(("", param));
                // SSA input numbers are ABI positions, including gaps. Preserve
                // annotations on stack arguments and structured object types.
                let reg = name
                    .strip_prefix("arg")
                    .or_else(|| name.strip_prefix("indirect"))
                    .and_then(|n| n.parse::<usize>().ok()?.checked_sub(1))
                    .and_then(|i| self.abi.args().get(i).copied())
                    .unwrap_or(name);
                let Some(t) = types.get(reg).filter(|t| *t != "unknown") else {
                    return param.to_owned();
                };
                // An SSA scalar may be an integer used as an address (e.g.
                // a device base). Refine established pointers, retaining
                // explicit scalar evidence when the two sources disagree.
                let deeper = t.starts_with("ptr<")
                    && (old == "ptr" || old.starts_with("ptr<bits") && t.starts_with("ptr<ptr"));
                if old.is_empty() || old == "unknown" || deeper {
                    format!("{t} {name}")
                } else {
                    param.to_owned()
                }
            })
            .collect::<Vec<_>>();
        format!("{prefix}({}) {{\n{body}", params.join(", "))
    }
}
