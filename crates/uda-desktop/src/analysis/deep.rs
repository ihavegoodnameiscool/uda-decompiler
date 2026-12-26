//! Read-only jobs share the loaded Session with the interactive decompiler.
//! A dropped ticket cancels queued work and interrupts decompilation at checkpoints.
use super::*;
use serde_json::{Value, json};
use std::sync::atomic::AtomicBool;

pub struct Ticket {
    pub rx: mpsc::Receiver<Value>,
    cancel: Arc<AtomicBool>,
}
impl Drop for Ticket {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
pub(super) struct Request {
    current: Arc<uda_analysis::reconstruction::Bindings>,
    candidate: Option<uda_analysis::reconstruction::Binding>,
    compare: Option<(Vec<crate::notebook::Note>, Vec<crate::notebook::Note>)>,
    kind: String,
    entries: Vec<u64>,
    offset: usize,
    tx: mpsc::Sender<Value>,
    cancel: Arc<AtomicBool>,
}
impl Analysis {
    pub fn inspect(&self, kind: &str, entries: Vec<u64>, offset: usize) -> Result<Ticket, String> {
        self.enqueue(kind, entries, offset, None)
    }
    pub fn enqueue(
        &self,
        kind: &str,
        entries: Vec<u64>,
        offset: usize,
        candidate: Option<uda_analysis::reconstruction::Binding>,
    ) -> Result<Ticket, String> {
        self.schedule(kind, entries, offset, candidate, None)
    }
    pub fn preview_changes(
        &self,
        entries: Vec<u64>,
        before: Vec<crate::notebook::Note>,
        after: Vec<crate::notebook::Note>,
    ) -> Result<Ticket, String> {
        self.schedule("changes", entries, 0, None, Some((before, after)))
    }
    fn schedule(
        &self,
        kind: &str,
        entries: Vec<u64>,
        offset: usize,
        candidate: Option<uda_analysis::reconstruction::Binding>,
        compare: Option<(Vec<crate::notebook::Note>, Vec<crate::notebook::Note>)>,
    ) -> Result<Ticket, String> {
        if entries.is_empty() || entries.len() > 4 {
            return Err("Supply one to four addresses".into());
        }
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.inspector
            .as_ref()
            .ok_or("Analysis unavailable")?
            .try_send(Request {
                compare,
                kind: kind.into(),
                candidate,
                current: self.bindings.clone(),
                entries,
                offset,
                tx,
                cancel: cancel.clone(),
            })
            .map_err(|_| "Analysis busy or unavailable")?;
        Ok(Ticket { rx, cancel })
    }
}
fn hex(a: u64) -> String {
    format!("{a:#x}")
}
fn query(s: &Session, r: &Request, a: u64) -> Result<Value, String> {
    let stop = || r.cancel.load(Ordering::Relaxed);
    let n = r.offset;
    let page = |text: &str| json!({"offset":n,"total":text.lines().count(),"lines":text.lines().skip(n).take(64).map(|l|&l[..l.floor_char_boundary(l.len().min(700))]).collect::<Vec<_>>()});
    let result = match r.kind.as_str() {
        "changes" => {
            let (before, after) = r.compare.as_ref().ok_or("Missing comparison")?;
            let report = s
                .decompile_cancellable(a, &stop)
                .map_err(|e| e.to_string())?;
            let inputs = report.input_evidence();
            let render = |items: &Vec<crate::notebook::Note>| {
                let book = crate::notebook::Book::preview(items.clone());
                let listing = s.reviewed_listing(&report, &book.bindings, &inputs);
                let code =
                    Code::from_listing(&report, listing.as_deref().unwrap_or(&report.pseudocode));
                crate::pseudocode::annotated(&code, &book).lines
            };
            let old = render(before);
            let new = render(after);
            let mut edits = vec![];
            for i in 0..old.len().max(new.len()) {
                if old.get(i) != new.get(i) {
                    if edits.len() >= 500 {
                        return Err("Over 500 changed lines. Narrow the selection.".into());
                    }
                    edits.push(json!([i + 1, old.get(i), new.get(i)]));
                }
            }
            {
                for n in after.iter().filter(|n| n.address == a && n.confirmed) {
                    if before.iter().any(|b| {
                        b.address == a
                            && b.kind == n.kind
                            && b.subject == n.subject
                            && b.text == n.text
                    }) {
                        continue;
                    }
                    let name = if n.kind == "binding" {
                        let binding: uda_analysis::reconstruction::Binding =
                            serde_json::from_str(&n.text).map_err(|_| "Invalid binding")?;
                        let input = inputs
                            .iter()
                            .find(|i| i.register == binding.register)
                            .ok_or("Input unavailable")?;
                        binding.validate(input)?;
                        if old.iter().any(|line| {
                            line.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                                .any(|t| t == binding.name)
                        }) {
                            return Err("A parameter name is already in use here".into());
                        }
                        if !new
                            .first()
                            .is_some_and(|s| s.contains(&binding.declaration()))
                        {
                            return Err(format!("Cannot render {} in this signature", binding.name));
                        }
                        binding.name
                    } else {
                        n.text.clone()
                    };
                    if !new.iter().any(|line| {
                        line.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                            .any(|t| t == name)
                    }) {
                        return Err(format!(
                            "{name} disappeared during rendering. Deselect conflicting edits."
                        ));
                    }
                }
            }
            json!({"edits":edits})
        }
        "review_input" => {
            let b = r.candidate.as_ref().ok_or("Missing proposal")?;
            let report = s
                .decompile_cancellable(a, &stop)
                .map_err(|e| e.to_string())?;
            let inputs = report.input_evidence();
            let input = inputs
                .iter()
                .find(|i| i.register == b.register)
                .ok_or("No SSA input in that register")?;
            b.validate(input)?;
            if r.current.iter().any(|((entry, reg), other)| {
                *entry == a && reg != &b.register && other.name == b.name
            }) || report
                .pseudocode
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|s| s == b.name)
            {
                return Err("Choose a distinct parameter name".into());
            }
            let before = s
                .reviewed_listing(&report, &r.current, &inputs)
                .unwrap_or_else(|| report.pseudocode.clone());
            let mut bindings = (*r.current).clone();
            bindings.insert((a, b.register.clone()), b.clone());
            let after = s
                .reviewed_listing(&report, &bindings, &inputs)
                .filter(|s| s != &before)
                .ok_or("No verified SSA rendering change")?;
            let old: Vec<_> = before.lines().collect();
            let new: Vec<_> = after.lines().collect();
            let edits = (0..old.len().max(new.len()))
                .filter(|&i| old.get(i) != new.get(i))
                .map(|i| json!([i + 1, old.get(i), new.get(i)]))
                .collect::<Vec<_>>();
            json!({"edits":edits,"input":input,"binding":b,"state":"Preview only. Accept in Project to apply."})
        }
        "trace_path" => {
            let target = *r.entries.get(1).ok_or("Need source and destination")?;
            let mut trace = s.trace(a, 6, 256, false).map_err(|e| e.to_string())?;
            trace.restrict_to(target).map_err(|e| e.to_string())?;
            let mut nodes = vec![];
            for node in trace.nodes.iter().skip(n).take(5) {
                if stop() {
                    return Err("Cancelled".into());
                }
                let addr = node.address;
                let detail = match s.decompile_in_trace(&trace, addr) {
                    Ok(c) => {
                        json!({"parameters":c.parameter_types(),"inputs":c.inputs,"site_arguments":c.call_inputs.iter().filter(|i|trace.edges.iter().any(|e|e.caller==addr&&e.address==i.address)).take(5).collect::<Vec<_>>(),"warnings":c.graph.warnings})
                    }
                    Err(e) => json!({"error":e.to_string()}),
                };
                nodes.push(json!({"entry":hex(addr),"analysis":detail}));
            }
            json!({"nodes":nodes,"total":trace.nodes.len(),"warnings":trace.warnings,"path_edges":trace.edges.iter().take(60).map(|e|json!([hex(e.caller),hex(e.address),e.target.map(hex),e.inferred])).collect::<Vec<_>>()})
        }
        "callees" | "callers" => {
            let trace = s
                .trace(a, 3, 96, r.kind == "callers")
                .map_err(|e| e.to_string())?;
            json!({"indexed":trace.indexed,"warnings":trace.warnings,"edges_total":trace.edges.len(),"edges":trace.edges.iter().skip(n).take(60).map(|c|json!({"from":hex(c.caller),"at":hex(c.address),"target":c.target.map(hex),"tail":c.tail,"inferred":c.inferred})).collect::<Vec<_>>()})
        }
        "cfg" | "instructions" | "memory_refs" => {
            let g = s.graph(a).map_err(|e| e.to_string())?;
            match r.kind.as_str() {
                "cfg" => {
                    json!({"warnings":g.warnings,"total":g.blocks.len(),"blocks":g.blocks.iter().skip(n).take(48).map(|b|json!({"address":hex(b.address),"count":b.instructions.len(),"last":b.instructions.last().map(|i|&i.text),"successors":b.successors.iter().copied().map(hex).collect::<Vec<_>>()})).collect::<Vec<_>>()})
                }
                "instructions" => {
                    json!({"instructions":g.blocks.iter().flat_map(|b|&b.instructions).skip(n).take(16).collect::<Vec<_>>() })
                }
                _ => {
                    let refs = s.data_references(&g);
                    json!({"total":refs.len(),"references":refs.into_iter().skip(n).take(100).map(|(pc,t)|[hex(pc),hex(t)]).collect::<Vec<_>>()})
                }
            }
        }
        _ => {
            let c = s
                .decompile_cancellable(a, &stop)
                .map_err(|e| e.to_string())?;
            let reviewed = if r.current.is_empty() || r.kind == "ssa" || r.kind == "arguments" {
                None
            } else {
                s.reviewed_listing(&c, &r.current, &c.input_evidence())
            };
            let detail = match r.kind.as_str() {
                "background_code" => page(reviewed.as_deref().unwrap_or(&c.pseudocode)),
                "ssa" => c
                    .ssa_listing()
                    .map(|v| page(&v))
                    .unwrap_or(json!({"unavailable":true})),
                "types" => {
                    json!({"abi":c.abi,"parameters":c.parameter_types(),"typed_code":page(&c.typed_listing()),"reviewed":reviewed.as_deref().map(page)})
                }
                "arguments" => {
                    json!({"inputs":c.inputs,"total":c.call_inputs.len(),"sites":c.call_inputs.iter().skip(n).take(16).collect::<Vec<_>>()})
                }
                "compare_functions" => {
                    json!({"signature":reviewed.as_deref().unwrap_or(&c.typed_listing()).lines().next(),"parameters":c.parameter_types(),"blocks":c.graph.blocks.len(),"calls":c.graph.calls.iter().take(12).map(|c|[Some(hex(c.address)),c.target.map(hex)]).collect::<Vec<_>>(),"excerpt":reviewed.as_deref().unwrap_or(&c.pseudocode).lines().skip(n).take(12).map(|l|&l[..l.floor_char_boundary(l.len().min(180))]).collect::<Vec<_>>()})
                }
                _ => return Err("Unknown analysis".into()),
            };
            json!({"mode":c.rendering,"warnings":c.graph.warnings.iter().take(8).collect::<Vec<_>>(),"detail":detail})
        }
    };
    Ok(json!({"address":hex(a),"result":result}))
}
pub(super) fn serve(s: &Session, requests: mpsc::Receiver<Request>, ctx: Context) {
    for r in requests {
        if r.cancel.load(Ordering::Relaxed) {
            continue;
        }
        let mut out = Vec::new();
        let roots = if r.kind == "trace_path" {
            &r.entries[..1]
        } else {
            &r.entries[..]
        };
        for pair in roots.chunks(2) {
            if r.cancel.load(Ordering::Relaxed) {
                break;
            }
            std::thread::scope(|scope| {
                let work =
                    |a| query(s, &r, a).unwrap_or_else(|e| json!({"address":hex(a),"error":e}));
                let second = pair.get(1).map(|&a| scope.spawn(move || work(a)));
                out.push(work(pair[0]));
                if let Some(job) = second {
                    out.push(job.join().unwrap_or(json!({"error":"Analysis failed"})));
                }
            });
        }
        if r.tx.send(Value::Array(out)).is_ok() {
            ctx.request_repaint();
        }
    }
}
