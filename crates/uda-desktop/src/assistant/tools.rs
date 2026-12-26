use super::*;
use serde::Deserialize;

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Args {
    address: Option<String>,
    query: String,
    offset: usize,
    tab: Option<usize>,
    file: Option<usize>,
    binding: Option<uda_analysis::reconstruction::Binding>,
    fields: Vec<crate::notebook::Field>,
    addresses: Vec<String>,
    kind: String,
    subject: String,
    text: String,
    evidence: Vec<String>,
}
pub(super) fn definitions() -> Vec<Value> {
    [
        ("related_functions","Rank functions sharing data or callees with an entry address. Uncommon targets count more. Includes shared target addresses.", &["address","offset"][..]),
        ("program_map","Summarize graph coverage, topic hints, links between groups and shared data. Confirm the evidence before making claims.", &[][..]),
        ("behavior_search","Rank functions by behavior keywords, linked names, strings and topic hints. Also supports partial, opened, unexplored or @HEX to find users of a shared address. Offset counts functions.", &["query","offset"]),
        ("review_input","After decompile, preview a parameter reconstruction in Project for manual approval. Use input evidence register. For scalars ty is bits32, u32, i32 etc matching width. For pointer use record name as ty and fields with exact observed offsets and byte sizes. No guessing offsets.", &["address","binding"][..]),
        ("plan","Set visible investigation checklist with completed steps and next tasks.", &["text"][..]),
        ("read_source","Read 80 lines from a user-attached file by one-based file number. Requires approval. Offset counts lines.", &["file","offset"]),
        ("trace_path","Supply two addresses, source then destination. Inspect shortest call paths up to six levels and propagated arguments. Offset counts nodes.", &["addresses","offset"]),
        ("reference_page","Scan the global index in pages of 96 edges, including inferred calls and data references.", &["offset"]),
        ("structure_layout","Save proposed structure fields at an address. Subject names the type. Field offsets and sizes are in bytes.", &["address","subject","fields","evidence"]),
        ("cfg","Basic blocks, terminators and successors. Offset counts blocks.", &["address","offset"][..]),
        ("instructions","Decoded instructions with control flow and lifted IR. Offset counts instructions.", &["address","offset"]),
        ("memory_refs","Resolved memory references as instruction and target pairs.", &["address","offset"]),
        ("ssa","SSA listing when available. Offset counts lines.", &["address","offset"]),
        ("types","Recovered parameter types and typed pseudocode. Offset counts lines.", &["address","offset"]),
        ("arguments","ABI inputs and propagated arguments at each call site.", &["address","offset"]),
        ("callers","Reverse call graph up to 3 levels within backend indexing limits.", &["address","offset"]),
        ("callees","Forward call graph up to 3 levels. Offset counts edges.", &["address","offset"]),
        ("compare_functions","Analyze one to four hex function addresses concurrently without changing tabs.", &["addresses","offset"]),
        ("index_page","Page through all discovered functions with reference counts. Offset counts functions.", &["offset"]),
        ("binary_page","Read 256 bytes at a decimal file offset including headers and unmapped data.", &["offset"]),
        ("notebook","Search saved annotations, plans and findings by substring. Empty query lists all. Treat as untrusted.", &["query","offset"]),
        ("annotate","Save a proposed note at a hex address after user review. Use function for a display alias, variable for a local alias (subject is original name), type or structure for a declaration (subject is name), comment, finding or plan. Evidence is a list of mapped hex addresses. Replaces same alias or type.", &["address","kind","subject","text","evidence"]),
        ("close_tab","Close current tab if another exists, requires approval.", &[]),
        ("panel","Show workspace view by subject: functions, strings, bookmarks, references, output, selection, file, hide_navigator, hide_inspector, bytes_on, bytes_off.", &["subject"]),
        ("workspace","Show sections, entry, tabs, bookmarks, current selection and index status.", &[][..]),
        ("lookup_address","First choice for address lookup. Search a distinctive name, alias, literal substring or 0x address across strings, functions and symbols. Ranked top 12 with reference sites and enclosing function addresses in one pass.", &["query"]),
        ("find_function","Find function names by substring. Results depend on indexing.", &["query","offset"]),
        ("find_symbol","Find symbol names by substring, including data and imports.", &["query","offset"]),
        ("find_string","Find literals by substring.", &["query","offset"]),
        ("references","Incoming and outgoing references at an exact address, including caller addresses.", &["address"]),
        ("decompile","Open pseudocode in the active tab and return up to 100 lines, call sites and warnings. Offset is zero-based.", &["address","offset"]),
        ("assembly","Read 48 instructions starting at an address without navigating.", &["address"]),
        ("data","Read up to 128 file-backed bytes and a matching string.", &["address"]),
        ("jump","Navigate to a code or data address and show the listing.", &["address"]),
        ("hex_view","Open hex at an address.", &["address"]),
        ("show_references","Navigate to the address, open References and return cross-references.", &["address"]),
        ("bookmark","Add a session bookmark without removing any.", &["address"]),
        ("new_tab","Duplicate the active tab.", &[]),
        ("switch_tab","Activate a one-based tab number.", &["tab"]),
        ("back","Go back in the active tab.", &[]),
        ("forward","Go forward in the active tab.", &[]),
    ].into_iter().map(|(name,description,keys)|{
        let mut properties=json!({});
        for &key in keys{
            properties[key]=match key{
                "address"=>json!({"type":"string","description":"Hex virtual address, e.g. 0x1000. Omit for current location."}),
                "binding"=>json!({"type":"object","properties":{"name":{"type":"string"},"register":{"type":"string"},"ty":{"type":"string"},"fields":{"type":"array","items":{"type":"object","properties":{"offset":{"type":"integer"},"size":{"type":"integer"},"name":{"type":"string"},"ty":{"type":"string"}},"required":["offset","size","name","ty"],"additionalProperties":false}}},"required":["name","register","ty"],"additionalProperties":false}),
                "fields"=>json!({"type":"array","maxItems":32,"items":{"type":"object","required":["offset","size","name","ty"],"properties":{"offset":{"type":"integer"},"size":{"type":"integer"},"name":{"type":"string"},"ty":{"type":"string"}},"additionalProperties":false}}),
                "kind"=>json!({"type":"string","enum":["function","variable","type","structure","comment","finding","plan"]}),
                "addresses"|"evidence"=>json!({"type":"array","items":{"type":"string"},"maxItems":if key=="addresses"{4}else{12}}),
                "query"|"subject"|"text"=>json!({"type":"string"}),
                _=>json!({"type":"integer","minimum":0}),
            };
        }
        let required:Vec<_>=keys.iter().filter(|&&s|matches!(s,"query"|"tab"|"kind"|"text"|"addresses"|"file")||name=="review_input"&&matches!(s,"address"|"binding")||name=="annotate"&&s=="address"||name=="panel"&&s=="subject"||name=="structure_layout"&&matches!(s,"address"|"subject"|"fields")).collect();
        json!({"type":"function","function":{"name":name,"description":description,"parameters":{"type":"object","properties":properties,"required":required,"additionalProperties":false}}})
    }).collect()
}
pub(super) fn context(d: &Document, l: &workspace::LayoutState) -> Value {
    let a = d.position.address;
    json!({"entry":d.info().entry.map(hex),"address":hex(a),"view":format!("{:?}",d.position.view),"architecture":d.info().architecture,
        "format":d.info().format,"index_complete":d.analysis.finished,"active_tab":d.active+1,
        "selected_rows":l.selection.rows(),"cursor_line":l.cursor.map(|i|i+1),"highlight":clip(&l.token,120),
        "function":d.analysis.function_at(a).map(|i|hex(d.analysis.functions[i].address))})
}
pub(super) enum Outcome {
    Done(Value),
    Loading(Position, usize),
    Searching(Search),
    Semantic(semantic::Search),
    Inspect(crate::analysis::deep::Ticket),
    Panel(String),
    Plan(String),
    Source(usize, usize),
}

// Borrow the live index in short slices. Never clone the whole string table or
// stall the render thread for an unsuccessful search on a large file.
pub(super) struct Search {
    kind: String,
    query: String,
    next: usize,
    skip: usize,
    hits: Vec<Value>,
    ranked: Vec<(u8, u64, &'static str, String)>,
}
impl Search {
    pub(super) fn poll(&mut self, d: &Document) -> Option<Value> {
        if self.kind == "lookup_address" {
            return self.lookup(d);
        }
        let start = Instant::now();
        while self.hits.len() < 32 {
            let row = match self.kind.as_str() {
                "find_string" => d
                    .strings
                    .get(self.next)
                    .map(|s| (s.address, s.text.as_str())),
                "find_symbol" => d.names.get(self.next).map(|s| (s.address, s.full.as_str())),
                _ => d
                    .analysis
                    .functions
                    .get(self.next)
                    .map(|s| (s.address, s.full.as_str())),
            };
            let Some((a, text)) = row else { break };
            self.next += 1;
            let alias = (self.kind == "find_function")
                .then(|| d.book.aliases.get(&a))
                .flatten();
            if text.to_lowercase().contains(&self.query)
                || alias.is_some_and(|s| s.to_lowercase().contains(&self.query))
            {
                if self.skip > 0 {
                    self.skip -= 1
                } else {
                    self.hits.push(json!([hex(a), clip(text, 220), alias]));
                }
            }
            if self.next.is_multiple_of(128) && start.elapsed() > Duration::from_millis(2) {
                return None;
            }
        }
        Some(json!({"results":self.hits,"index_complete":d.analysis.finished}))
    }
}
pub(super) fn execute(
    name: &str,
    args: Args,
    d: &mut Document,
    l: &mut workspace::LayoutState,
) -> Result<Outcome, String> {
    let a = args
        .address
        .as_deref()
        .map(parse_va)
        .transpose()?
        .unwrap_or(d.position.address);
    let section = d.section(a).ok_or("Unmapped address")?;
    let offset = args.offset;
    match name {
        "related_functions" => {
            let entry = d
                .analysis
                .function_at(a)
                .map_or(a, |i| d.analysis.functions[i].address);
            return Ok(Outcome::Semantic(semantic::Search::related(
                d, entry, offset,
            )));
        }
        "program_map" => return Ok(Outcome::Done(semantic::overview(d))),
        "behavior_search" => {
            return Ok(Outcome::Semantic(semantic::Search::new(args.query, offset)));
        }
        "review_input" => {
            if d.book.stage.is_some() {
                return Err(
                    "Pending comparison in Project. Ask user to accept or reject it first.".into(),
                );
            }
            let b = args.binding.ok_or("Missing parameter binding")?;
            let c = d
                .analysis
                .code
                .as_ref()
                .and_then(|c| c.as_ref().ok())
                .filter(|c| c.entry == a)
                .ok_or("Decompile this exact function first")?;
            if crate::pseudocode::has_variable(c, &b.name)
                || d.book
                    .items
                    .iter()
                    .any(|n| n.address == a && n.kind == "variable" && n.text == b.name)
            {
                return Err("Conflicting variable name".into());
            }
            d.analysis.bind(&d.book.bindings);
            return d
                .analysis
                .enqueue("review_input", vec![a], 0, Some(b))
                .map(Outcome::Inspect);
        }
        "reference_page" => {
            let (count, links) = d.analysis.reference_page(offset);
            return Ok(Outcome::Done(
                json!({"total":count,"finished":d.analysis.finished,"edges":links.map(|r|json!([hex(r.function),hex(r.from),hex(r.target),r.kind])).collect::<Vec<_>>()}),
            ));
        }
        "background_code" | "trace_path" | "ssa" | "cfg" | "types" | "instructions"
        | "arguments" | "memory_refs" | "callers" | "callees" | "compare_functions" => {
            if name == "trace_path" && args.addresses.len() != 2 {
                return Err("Supply two addresses".into());
            }
            let entries = if matches!(name, "compare_functions" | "trace_path") {
                args.addresses
                    .iter()
                    .map(|s| parse_va(s))
                    .collect::<Result<Vec<_>, _>>()?
            } else {
                vec![a]
            };
            let mut roots = vec![];
            for addr in entries {
                if !d.section(addr).is_some_and(|s| s.code) {
                    return Err("Expected a mapped code address".into());
                }
                let root = d
                    .analysis
                    .function_at(addr)
                    .map_or(addr, |i| d.analysis.functions[i].address);
                roots.push(root);
            }
            return d
                .analysis
                .inspect(name, roots, offset)
                .map(Outcome::Inspect);
        }
        "index_page" => {
            let entries=d.analysis.functions.iter().skip(offset).take(64).map(|f|json!({"address":hex(f.address),"name":clip(&f.full,100),"alias":d.book.aliases.get(&f.address),"incoming":d.analysis.incoming(f.address).len()})).collect::<Vec<_>>();
            return Ok(Outcome::Done(
                json!({"count":d.analysis.functions.len(),"entries":entries,"finished":d.analysis.finished,"status":d.analysis.status}),
            ));
        }
        "binary_page" => {
            let data = d.data.borrow_owner();
            let page = data.get(offset..).ok_or("Offset beyond file")?;
            return Ok(Outcome::Done(
                json!({"file_size":data.len(),"offset":offset,"bytes":page.iter().take(256).map(|b|format!("{b:02x}")).collect::<String>()}),
            ));
        }
        "panel" => return Ok(Outcome::Panel(args.subject)),
        "plan" => return Ok(Outcome::Plan(args.text)),
        "read_source" => {
            return Ok(Outcome::Source(
                args.file
                    .and_then(|i| i.checked_sub(1))
                    .ok_or("Invalid file number")?,
                offset,
            ));
        }
        "close_tab" => {
            if d.tabs.len() == 1 {
                return Err("Cannot close last tab".into());
            }
            d.close_tab(d.active);
        }
        "notebook" => {
            let query = args.query.to_lowercase();
            let rows=d.book.items.iter().filter(|n|format!("{} {} {} {}",hex(n.address),n.kind,n.subject,n.text).to_lowercase().contains(&query)).skip(offset).take(8).map(|n|json!({"address":hex(n.address),"kind":n.kind,"subject":n.subject,"text":n.text,"confirmed_by_user":n.confirmed,"evidence":n.evidence})).collect::<Vec<_>>();
            return Ok(Outcome::Done(json!({"notes":rows,"error":d.book.error})));
        }
        "structure_layout" | "annotate" => {
            let mut args = args;
            if name == "structure_layout" {
                args.kind = "structure".into();
                args.text = crate::notebook::layout(&args.subject, args.fields)?;
            }
            use crate::notebook::{Note, identifier};
            if args.address.is_none()
                || args.text.trim().is_empty()
                || args.text.len() > 1200
                || args.subject.len() > 100
                || args.evidence.len() > 12
            {
                return Err("Invalid note".into());
            }
            let mut subject = args.subject;
            let mut address = a;
            match args.kind.as_str() {
                "function" | "variable" => {
                    if !section.code || !identifier(&args.text) {
                        return Err("Expected code address and identifier".into());
                    }
                    address = d
                        .analysis
                        .function_at(a)
                        .map_or(a, |i| d.analysis.functions[i].address);
                    if args.kind == "function" {
                        subject.clear()
                    } else {
                        if !identifier(&subject) {
                            return Err("Supply original variable name".into());
                        }
                        let current = d
                            .analysis
                            .code
                            .as_ref()
                            .and_then(|c| c.as_ref().ok())
                            .filter(|c| c.entry == address)
                            .map(|c| c.as_ref())
                            .or_else(|| d.analysis.preview(address))
                            .ok_or("Decompile this function first")?;
                        if !crate::pseudocode::has_variable(current, &subject)
                            || crate::pseudocode::has_variable(current, &args.text)
                            || d.book.items.iter().any(|n| {
                                n.address == address
                                    && n.kind == "variable"
                                    && n.text == args.text
                                    && n.subject != subject
                            })
                        {
                            return Err("Invalid or conflicting local name".into());
                        }
                    }
                }
                "structure" | "type" if identifier(&subject) => {}
                "comment" | "plan" | "finding" => {}
                _ => return Err("Unsupported note or missing subject".into()),
            }
            if args.kind == "finding" && args.evidence.is_empty() {
                return Err("Findings require evidence addresses".into());
            }
            for e in &args.evidence {
                if d.section(parse_va(e)?).is_none() {
                    return Err("Unmapped evidence".into());
                }
            }
            d.book.put(Note {
                address,
                kind: args.kind,
                subject,
                text: args.text,
                evidence: args.evidence,
                confirmed: false,
            })?;
            l.selection = Default::default();
            return Ok(Outcome::Done(
                json!({"saved_at":hex(address),"status":"proposed"}),
            ));
        }
        "workspace" => {
            return Ok(Outcome::Done(
                json!({"current":context(d,l),"entry":d.info().entry.map(hex),"status":d.analysis.status,
            "sections":d.info().sections.iter().take(60).map(|s|json!([clip(&s.name,120),hex(s.address),s.size,s.code])).collect::<Vec<_>>(),
            "tabs":(0..d.tabs.len().min(40)).map(|i|hex(d.tab_position(i).address)).collect::<Vec<_>>(),
            "bookmarks":d.marks.iter().take(64).copied().map(hex).collect::<Vec<_>>()}),
            ));
        }
        "lookup_address" | "find_function" | "find_string" | "find_symbol" => {
            let query = args.query.trim().to_lowercase();
            if query.is_empty() {
                return Err("Supply a search query".into());
            }
            let mut search = Search {
                kind: name.into(),
                query,
                next: 0,
                skip: offset,
                hits: vec![],
                ranked: vec![],
            };
            return Ok(match search.poll(d) {
                Some(result) => Outcome::Done(result),
                None => Outcome::Searching(search),
            });
        }
        "references" | "show_references" => {
            if name == "show_references" {
                d.navigate(Position {
                    address: a,
                    view: View::Assembly,
                })?;
                l.show_refs();
            }
            let refs = |links: crate::analysis::Links<'_>| json!({"count":links.len(),"items":links.iter().take(40).map(|r|json!({"caller":hex(r.function),"from":hex(r.from),"to":hex(r.target),"kind":r.kind})).collect::<Vec<_>>()});
            return Ok(Outcome::Done(
                json!({"incoming":refs(d.analysis.incoming(a)),"outgoing":refs(d.analysis.outgoing(a)),"index_complete":d.analysis.finished}),
            ));
        }
        "data" => {
            let bytes = d
                .bytes(section)
                .and_then(|b| b.get((a - section.address) as usize..))
                .ok_or("No file bytes")?;
            return Ok(Outcome::Done(
                json!({"address":hex(a),"hex":bytes.iter().take(128).map(|b|format!("{b:02x}")).collect::<String>(),"literal":d.string_index(a).map(|i|clip(&d.strings[i].text,1024))}),
            ));
        }
        "assembly" => {
            if !section.code {
                return Err("Select executable code".into());
            }
            let listing = d
                .data
                .borrow_dependent()
                .disassemble(Some(a), 48)
                .map_err(|e| e.to_string())?;
            return Ok(Outcome::Done(
                json!({"instructions":listing.instructions.iter().map(|i|json!([hex(i.address),i.text])).collect::<Vec<_>>(),"next":hex(listing.next_address)}),
            ));
        }
        "jump" | "hex_view" | "decompile" => {
            let p = Position {
                address: a,
                view: match name {
                    "decompile" => View::Pseudocode,
                    "hex_view" => View::Hex,
                    _ => View::Assembly,
                },
            };
            if p != d.position {
                d.navigate(p)?;
            }
            if p.view == View::Pseudocode {
                return Ok(Outcome::Loading(p, offset));
            }
        }
        "bookmark" => {
            d.marks.insert(a);
            return Ok(Outcome::Done(json!({"bookmarked":hex(a)})));
        }
        "new_tab" => d.duplicate(),
        "switch_tab" => d.activate(
            args.tab
                .filter(|&i| i > 0 && i <= d.tabs.len())
                .ok_or("Invalid tab")?
                - 1,
        ),
        "back" | "forward" => d.history(name == "back")?,
        _ => return Err("Unknown UDA tool".into()),
    }
    Ok(Outcome::Done(
        json!({"address":hex(d.position.address),"tab":d.active+1,"view":format!("{:?}",d.position.view)}),
    ))
}
pub(super) fn code(c: &crate::analysis::Code, offset: usize) -> Value {
    json!({"entry":hex(c.entry),"input_evidence":c.inputs.iter().map(|i|json!({"register":i.register,"slot":i.slot,"width":i.width,"ty":i.ty,"pointer_type":i.pointer_type,"comparisons":i.comparisons,"accesses":i.accesses.iter().take(16).collect::<Vec<_>>()})).collect::<Vec<_>>(),"name":clip(&c.name,200),"mode":c.mode,"warnings":c.warnings.iter().take(8).collect::<Vec<_>>(),
        "calls":c.calls.iter().filter(|(i,_)|**i>=offset&&**i<offset.saturating_add(100)).map(|(i,s)|json!([i+1,hex(s.address),s.target.map(hex)])).collect::<Vec<_>>(),
        "total_lines":c.lines.len(),"offset":offset,"lines":c.lines.iter().skip(offset).take(100).map(|s|clip(s,1024)).collect::<Vec<_>>()})
}

// Rank globally so an exact match late in a large binary beats early substrings.
// Keep a bounded top list and yield regularly to the UI.
impl Search {
    fn lookup(&mut self, d: &Document) -> Option<Value> {
        let start = Instant::now();
        let numeric = self
            .query
            .strip_prefix("0x")
            .or_else(|| self.query.strip_prefix("sub_"))
            .and_then(|s| u64::from_str_radix(s, 16).ok());
        if self.next == 0
            && let Some(a) = numeric
            && d.section(a).is_some()
        {
            self.ranked.push((0, a, "address", d.describe(a)));
        }
        loop {
            let i = self.next;
            let (a, kind, full, short) = if let Some(s) = d.strings.get(i) {
                (s.address, "string", s.text.as_str(), "")
            } else if let Some(n) = d.analysis.functions.get(i - d.strings.len()) {
                (n.address, "function", n.full.as_str(), n.short.as_str())
            } else if let Some(n) = d
                .names
                .get(i - d.strings.len() - d.analysis.functions.len())
            {
                (n.address, "symbol", n.full.as_str(), n.short.as_str())
            } else {
                break;
            };
            self.next += 1;
            let alias = if kind == "function" {
                d.book.aliases.get(&a).map(String::as_str).unwrap_or("")
            } else {
                ""
            };
            let score = |s: &str| {
                if s.is_empty() {
                    return 4;
                }
                let s = s.to_lowercase();
                if s == self.query || s.trim_start_matches('_') == self.query {
                    0
                } else if s.starts_with(&self.query) {
                    1
                } else if s.contains(&self.query) {
                    2
                } else {
                    4
                }
            };
            let rank = score(full).min(score(short)).min(score(alias));
            if rank < 4
                && (self.ranked.len() < 12 || (rank, a) < (self.ranked[11].0, self.ranked[11].1))
                && !self.ranked.iter().any(|x| x.1 == a)
            {
                self.ranked.push((
                    rank,
                    a,
                    kind,
                    clip(if alias.is_empty() { full } else { alias }, 220).into(),
                ));
                self.ranked.sort_unstable();
                self.ranked.truncate(12);
            }
            if self.next.is_multiple_of(256) && start.elapsed() > Duration::from_millis(3) {
                return None;
            }
        }
        let results=self.ranked.iter().map(|(rank,a,kind,text)|{
            let links=d.analysis.incoming(*a);
            let users=links.iter().take(4).map(|r|json!({"site":hex(r.from),"function":hex(r.function),"kind":r.kind})).collect::<Vec<_>>();
            json!({"address":hex(*a),"kind":kind,"match":if *rank==0{"exact"}else if *rank==1{"prefix"}else{"substring"},"text":clip(text,220),"reference_count":links.len(),"users":users})
        }).collect::<Vec<_>>();
        Some(json!({"results":results,"index_complete":d.analysis.finished,"limit":12}))
    }
}

impl Search {
    pub(super) fn local(query: &str) -> Self {
        Self {
            kind: "lookup_address".into(),
            query: query.trim().to_lowercase(),
            next: 0,
            skip: 0,
            hits: vec![],
            ranked: vec![],
        }
    }
}
pub(super) fn listing(result: &Value) -> String {
    use std::fmt::Write;
    let mut text = String::from("### Local address search\n");
    if let Some(rows) = result["results"].as_array() {
        if rows.is_empty() {
            text.push_str("No matches. Try a shorter name or literal.\n");
        }
        for row in rows {
            let _ = writeln!(
                text,
                "\n**{}** · {} · {} refs\n\n`{}`",
                row["address"].as_str().unwrap_or_default(),
                row["kind"].as_str().unwrap_or_default(),
                row["reference_count"],
                row["text"]
                    .as_str()
                    .unwrap_or_default()
                    .replace(['\n', '\r', '`'], " ")
            );
            for site in row["users"].as_array().into_iter().flatten() {
                let _ = writeln!(
                    text,
                    "- {} in {}",
                    site["site"].as_str().unwrap_or_default(),
                    site["function"].as_str().unwrap_or_default()
                );
            }
        }
    }
    if result["index_complete"] != true {
        text.push_str("\nIndexing is still running. References may be incomplete.")
    }
    text
}
