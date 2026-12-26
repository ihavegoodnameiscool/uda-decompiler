//! Streaming coverage. Each function contributes at most once to each reason.
//! A diagnostic can describe a valid program (for example a deliberate trap).
use super::*;

#[derive(Default, Debug, Serialize)]
pub struct Finding {
    pub functions: usize,
    pub occurrences: usize,
    pub example_functions: Vec<u64>,
}
impl Finding {
    fn record(&mut self, entry: u64, count: usize) {
        self.functions += 1;
        self.occurrences += count;
        if self.example_functions.len() < 3 {
            self.example_functions.push(entry);
        }
    }
}

#[derive(Default, Debug, Serialize)]
pub struct Report {
    pub candidates: usize,
    pub failed_starts: usize,
    /// Failed starts or at least one graph warning, independent of rendering.
    pub incomplete: usize,
    pub with_warnings: usize,
    pub graph_issues: BTreeMap<&'static str, Finding>,
    pub decompiler_issues: BTreeMap<&'static str, Finding>,
    /// One primary reason per non-SSA body, in builder guard order.
    pub fallback_reasons: BTreeMap<&'static str, Finding>,
    pub renderers: BTreeMap<&'static str, usize>,
    pub memory_bodies: usize,
    pub memory: ssa::MemoryStats,
    pub record_bodies: usize,
    pub field_bodies: usize,
    pub partial_calls: usize,
    pub contextual_sites: usize,
    pub contextual_edges: usize,
    pub dispatch_limit: bool,
    pub site_bounded_calls: usize,
    pub callback_setup_hints: usize,
    pub callback_candidate_sites: usize,
    pub callback_contracts: usize,
    pub open_callback_contracts: usize,
    pub callback_loads: usize,
    pub tentative_literals: usize,
    pub corroborated_calls: usize,
    pub repeated_widths: usize,
    pub explicit_frames: usize,
    pub goto_bodies: usize,
    pub goto_statements: usize,
    pub structured_loops: usize,
    pub break_statements: usize,
    pub continue_statements: usize,
    pub result_views: usize,
    pub partial_reasons: BTreeMap<&'static str, Finding>,
    pub partial_with_registers: usize,
    pub instruction_visits: usize,
    pub nonreturning_calls: usize,
    pub inferred_nonreturning_calls: usize,
    pub jump_tables: usize,
    pub table_cases: usize,
    pub known_prototypes: usize,
    pub opaque_visits: usize,
    pub opaque_mnemonics: BTreeMap<String, Finding>,
}

fn graph_reason(w: &str) -> &'static str {
    match w.split(" at ").next().unwrap_or_default() {
        "instruction budget reached" => "instruction limit",
        "control leaves estimated function range" => "outside estimated range",
        "invalid or truncated instruction" => "decode failure",
        "overlapping instruction" => "overlapping instructions",
        "possible tail transfer" => "possible tail transfer",
        "control stops" => "explicit stop",
        "unresolved indirect branch" => "indirect branch",
        "unresolved indirect call" => "indirect call",
        _ => "other graph warning",
    }
}
impl Report {
    pub fn failed(&mut self, entry: u64) {
        self.candidates += 1;
        self.failed_starts += 1;
        self.incomplete += 1;
        self.graph_issues
            .entry("failed start")
            .or_default()
            .record(entry, 1);
    }
    /// Cheap path used by desktop indexing. No instruction scan or decompilation.
    pub fn graph(&mut self, graph: &Graph) {
        self.candidates += 1;
        self.with_warnings += usize::from(!graph.warnings.is_empty());
        let entry = graph.function.address;
        let mut reasons = BTreeMap::new();
        for w in &graph.warnings {
            if w.contains(" unlifted instructions retained")
                || w.contains(" register values unavailable after calls")
                || w.contains(" unproven entry registers retained")
                || w.starts_with("incomplete callee arguments")
                || w.starts_with("unresolved flag dependencies")
                || w.starts_with("stack arguments inferred")
            {
                continue;
            }
            *reasons.entry(graph_reason(w)).or_default() += 1;
        }
        self.incomplete += usize::from(!reasons.is_empty());
        for (key, n) in reasons {
            self.graph_issues.entry(key).or_default().record(entry, n);
        }
    }
    fn instructions(&mut self, graph: &Graph) {
        let mut ops = BTreeMap::new();
        for b in &graph.blocks {
            self.instruction_visits += b.instructions.len();
            for i in &b.instructions {
                self.nonreturning_calls += usize::from(i.no_return);
                self.inferred_nonreturning_calls += usize::from(i.inferred_no_return);
                if let Flow::Switch(t) = &i.flow {
                    self.jump_tables += 1;
                    self.table_cases += t.targets.len();
                }
                if i.effects.iter().any(|e| matches!(e, Effect::Opaque)) {
                    self.opaque_visits += 1;
                    *ops.entry(i.text.split_whitespace().next().unwrap_or("?"))
                        .or_default() += 1;
                }
            }
        }
        for (op, n) in ops {
            self.opaque_mnemonics
                .entry(op.into())
                .or_default()
                .record(graph.function.address, n);
        }
    }
    pub fn decompiled(&mut self, d: &Decompilation) {
        let before = self.goto_statements;
        for line in d.pseudocode.lines().map(str::trim) {
            let control = line.starts_with("if ") || line.starts_with("case ");
            self.goto_statements += usize::from(
                line.starts_with("goto ")
                    || control && line.contains(" goto ") && line.ends_with(';'),
            );
            self.structured_loops +=
                usize::from(line.starts_with("while (") || line.starts_with("do {"));
            self.break_statements +=
                usize::from(line == "break;" || control && line.ends_with(" break;"));
            self.continue_statements +=
                usize::from(line == "continue;" || control && line.ends_with(" continue;"));
        }
        self.goto_bodies += usize::from(self.goto_statements > before);
        let previous_gaps = self.incomplete;
        self.graph(&d.graph);
        let old = self.opaque_visits;
        self.instructions(&d.graph);
        let rendered = match d.rendering {
            Rendering::Declaration => "external declaration",
            Rendering::Ssa => "typed SSA",
            Rendering::PartialSsa => "partial SSA",
            Rendering::Registers => "registers",
            Rendering::FloatingSsa => "floating SSA",
            Rendering::Formula => "formula",
        };
        *self.renderers.entry(rendered).or_default() += 1;
        let partial = d.call_inputs.iter().filter(|s| s.partial).count();
        if !matches!(
            d.rendering,
            Rendering::Ssa | Rendering::PartialSsa | Rendering::FloatingSsa | Rendering::Declaration
        ) {
            let reason = if self.incomplete != previous_gaps {
                "graph warning"
            } else if self.opaque_visits > old {
                "unlifted instruction"
            } else if ssa::exceeds_limits(&d.graph) {
                "SSA size limit"
            } else if let Some(s) = &d.ssa {
                if s.values.iter().any(|v| matches!(v.op, ssa::Op::Unknown)) {
                    "unknown SSA input"
                } else if s.values.iter().any(|v| {
                    matches!(v.op, ssa::Op::Input) && matches!(v.location.as_str(), "sp" | "rsp")
                }) {
                    "unresolved stack access"
                } else {
                    "unsupported SSA rendering"
                }
            } else {
                "other SSA construction failure"
            };
            self.fallback_reasons
                .entry(reason)
                .or_default()
                .record(d.graph.function.address, 1);
        }
        self.known_prototypes += d
            .call_inputs
            .iter()
            .filter(|c| c.prototype.is_some())
            .count();
        let mut reasons = BTreeMap::new();
        for key in d.call_inputs.iter().filter_map(|s| s.partial_reason) {
            *reasons.entry(key).or_default() += 1;
        }
        for (key, n) in reasons {
            self.partial_reasons
                .entry(key)
                .or_default()
                .record(d.graph.function.address, n);
        }
        self.corroborated_calls += d
            .call_inputs
            .iter()
            .filter(|c| !c.corroborated.is_empty())
            .count();
        self.result_views += d
            .call_inputs
            .iter()
            .filter(|c| c.result_view.is_some())
            .count();
        self.repeated_widths += d
            .call_inputs
            .iter()
            .filter(|c| {
                c.arguments
                    .iter()
                    .flatten()
                    .any(|a| a.caller_width.is_some())
            })
            .count();
        self.explicit_frames += usize::from(
            d.rendering == Rendering::PartialSsa
                && d.ssa.as_ref().is_some_and(ssa::Ssa::explicit_frame),
        );
        if let Some(s) = &d.ssa {
            let m = &s.memory;
            self.memory_bodies +=
                usize::from(m.forwarded_loads + m.reused_loads + m.joined_loads > 0);
            self.memory.forwarded_loads += m.forwarded_loads;
            self.memory.reused_loads += m.reused_loads;
            self.memory.joined_loads += m.joined_loads;
        }
        self.record_bodies += usize::from(
            d.ssa
                .as_ref()
                .is_some_and(|s| !s.records.is_empty() || s.result_record.is_some()),
        );
        self.field_bodies +=
            usize::from(d.pseudocode.contains("->field_") || d.pseudocode.contains("->vtable"));
        self.partial_calls += partial;
        self.callback_setup_hints += d
            .call_inputs
            .iter()
            .filter(|s| !s.callback_setup.is_empty())
            .count();
        for c in &d.call_inputs {
            self.callback_candidate_sites += usize::from(!c.candidates.is_empty());
            self.callback_contracts +=
                usize::from(c.target.is_none() && !c.partial && c.site_evidence.is_some());
            self.open_callback_contracts +=
                usize::from(c.partial_reason == Some("indirect target"));
            self.callback_loads += usize::from(c.callback_load.is_some());
            self.tentative_literals += c
                .possible
                .iter()
                .filter(|a| c.inline_hint(a.register) && a.literal.is_some())
                .count();
        }
        self.site_bounded_calls += d
            .call_inputs
            .iter()
            .filter(|s| !s.partial && s.site_evidence.is_some())
            .count();
        self.partial_with_registers += d
            .call_inputs
            .iter()
            .filter(|s| s.partial && s.arguments.as_ref().is_some_and(|args| !args.is_empty()))
            .count();
        for (key, n) in [
            ("unlifted instruction", self.opaque_visits - old),
            ("partial call", partial),
            (
                "unproven preserved register",
                d.ssa.as_ref().map_or(0, |s| s.unresolved_preserved(d.abi)),
            ),
            (
                "unavailable register after call",
                d.ssa.as_ref().map_or(0, ssa::Ssa::live_clobbers),
            ),
            (
                "unspecified result word",
                d.ssa.as_ref().map_or(0, ssa::Ssa::uncertain_results),
            ),
            (
                "inferred stack arguments",
                d.call_inputs
                    .iter()
                    .filter(|c| !c.stack_arguments.is_empty())
                    .count(),
            ),
            (
                "unresolved flags",
                d.graph
                    .warnings
                    .iter()
                    .filter(|s| s.starts_with("unresolved flag"))
                    .count(),
            ),
            ("SSA size limit", usize::from(ssa::exceeds_limits(&d.graph))),
            (
                "SSA built but not printable",
                usize::from(
                    d.ssa.is_some()
                        && !matches!(d.rendering, Rendering::Ssa | Rendering::PartialSsa),
                ),
            ),
        ] {
            if n != 0 {
                self.decompiler_issues
                    .entry(key)
                    .or_default()
                    .record(d.graph.function.address, n);
            }
        }
    }
    pub fn scan(session: &Session<'_, '_>, decompile: bool) -> Self {
        let mut report = Self::default();
        let mut dispatch = DispatchIndex::default();
        let mut sites = BTreeSet::new();
        for f in session.functions() {
            if decompile {
                match session.decompile(f.address) {
                    Ok(d) => {
                        for s in dispatch.observe(session, &d.graph) {
                            sites.insert((s.caller, s.address));
                            report.contextual_edges += 1;
                        }
                        report.decompiled(&d);
                    }
                    Err(_) => report.failed(f.address),
                }
            } else {
                match session.graph(f.address) {
                    Ok(g) => {
                        report.graph(&g);
                        report.instructions(&g);
                    }
                    Err(_) => report.failed(f.address),
                }
            }
        }
        report.contextual_sites = sites.len();
        report.dispatch_limit = dispatch.exhausted();
        report
    }
    pub fn graph_lines(&self) -> Vec<String> {
        lines(
            "Graph",
            self.graph_issues.iter().map(|(&k, v)| (k, v)),
            usize::MAX,
        )
    }
    pub fn summary(&self) -> String {
        let mut out = vec![
            format!(
                "{} candidates, {} incomplete graphs ({} failed starts), {} with warnings",
                self.candidates, self.incomplete, self.failed_starts, self.with_warnings
            ),
            format!(
                "{} instruction visits, {} opaque",
                self.instruction_visits, self.opaque_visits
            ),
        ];
        out.push(format!(
            "{} non-returning call sites ({} inferred from control flow), {} jump tables, {} cases",
            self.nonreturning_calls,
            self.inferred_nonreturning_calls,
            self.jump_tables,
            self.table_cases
        ));
        out.extend(self.graph_lines());
        if !self.renderers.is_empty() {
            out.push(format!(
                "{} context-dependent edges at {} indirect sites{}",
                self.contextual_edges,
                self.contextual_sites,
                if self.dispatch_limit {
                    " (budget reached)"
                } else {
                    ""
                }
            ));
            out.push(format!("Rendering {:?}", self.renderers));
            out.push(format!("Memory SSA in {} bodies, {} reads supplied by stores, {} by earlier reads and {} via block entries",self.memory_bodies,self.memory.forwarded_loads,self.memory.reused_loads,self.memory.joined_loads));
            out.push(format!(
                "Bodies with inferred records {} ({} with visible field accesses)",
                self.record_bodies, self.field_bodies
            ));
            out.push(format!(
                "{} call sites with library or runtime prototypes",
                self.known_prototypes
            ));
            out.extend(lines(
                "Fallback",
                self.fallback_reasons.iter().map(|(&k, v)| (k, v)),
                usize::MAX,
            ));
            out.push(format!(
                "{} partial call sites, {} with known register reads",
                self.partial_calls, self.partial_with_registers
            ));
            out.push(format!(
                "{} argument lists inferred for this invocation only, {} callbacks with setup hints",
                self.site_bounded_calls, self.callback_setup_hints
            ));
            out.push(format!(
                "{} callbacks with candidate targets, {} inferred callback argument lists, {} still open",
                self.callback_candidate_sites, self.callback_contracts, self.open_callback_contracts
            ));
            out.push(format!(
                "{} callback load offsets, {} string literals in tentative arguments",
                self.callback_loads, self.tentative_literals
            ));
            out.push(format!(
                "{} sites with consistent register widths, {} with extra argument hints, {} with consistent result uses",
                self.repeated_widths, self.corroborated_calls, self.result_views
            ));
            out.extend(lines(
                "Partial",
                self.partial_reasons.iter().map(|(&k, v)| (k, v)),
                usize::MAX,
            ));
            out.extend(lines(
                "Decompiler",
                self.decompiler_issues.iter().map(|(&k, v)| (k, v)),
                usize::MAX,
            ));
        }
        out.extend(lines(
            "Opaque",
            self.opaque_mnemonics.iter().map(|(k, v)| (k.as_str(), v)),
            24,
        ));
        out.join("\n")
    }
}
fn lines<'a>(
    group: &str,
    items: impl Iterator<Item = (&'a str, &'a Finding)>,
    limit: usize,
) -> Vec<String> {
    let mut rows = items.collect::<Vec<_>>();
    rows.sort_by_key(|(_, v)| std::cmp::Reverse((v.functions, v.occurrences)));
    rows.into_iter()
        .take(limit)
        .map(|(key, f)| {
            format!(
                "{group} · {key} · {} functions · {} occurrences · e.g. {}",
                f.functions,
                f.occurrences,
                f.example_functions
                    .iter()
                    .map(|a| format!("{a:#x}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counting_is_per_function_and_examples_are_bounded() {
        let mut r = Report::default();
        let mut g = Graph {
            function: Function {
                address: 1,
                name: "f".into(),
                symbol: None,
                size: 4,
                source: "test",
            },
            blocks: vec![],
            calls: vec![],
            warnings: vec!["unresolved flag dependencies retained as flags(...)".into()],
        };
        r.graph(&g);
        assert_eq!(r.incomplete, 0);
        g.warnings.extend(
            [
                "unresolved indirect branch at 0x10",
                "unresolved indirect branch at 0x20",
                "control stops at 0x30",
            ]
            .map(String::from),
        );
        for a in 2..=6 {
            g.function.address = a;
            r.graph(&g)
        }
        r.failed(7);
        assert_eq!((r.candidates, r.incomplete, r.with_warnings), (7, 6, 6));
        let f = &r.graph_issues["indirect branch"];
        assert_eq!((f.functions, f.occurrences), (5, 10));
        assert_eq!(f.example_functions, [2, 3, 4]);
    }
}
