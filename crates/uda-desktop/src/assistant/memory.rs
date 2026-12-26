//! Bounded, document-scoped notes independent of the visible scrollback.
//! Never replay protocol fragments, hidden reasoning or attached file bodies.
use super::*;

#[derive(Default)]
pub(super) struct Memory(VecDeque<Turn>);
struct Turn {
    question: String,
    origin: String,
    observations: VecDeque<String>,
    answer: String,
}
impl Memory {
    pub fn begin(&mut self, q: &str, address: u64) {
        if self.0.len() >= 16 {
            self.0.pop_front();
        }
        self.0.push_back(Turn {
            question: clip(q, 8000).into(),
            origin: hex(address),
            observations: Default::default(),
            answer: String::new(),
        });
    }
    pub fn finish(&mut self, text: &str) {
        if let Some(t) = self.0.back_mut() {
            t.answer = clip(text, 4000).into()
        }
    }
    pub fn record(&mut self, s: String) {
        if let Some(t) = self.0.back_mut() {
            if t.observations.len() >= 48 {
                t.observations.pop_front();
            }
            t.observations.push_back(s);
        }
    }
    pub fn history(&self) -> Value {
        let mut rows = vec![];
        let mut left = 24000usize;
        for t in self.0.iter().rev() {
            let mut evidence = vec![];
            // Reserve room for prior questions even after many tool calls.
            let mut per_turn = 12000;
            // Keep the initial search hit even after many later inspections.
            let first = t.observations.front().filter(|s| s.len() <= left);
            if let Some(s) = first {
                left -= s.len();
                per_turn -= s.len();
            }
            for s in t.observations.iter().skip(1).rev() {
                if s.len() > left || s.len() > per_turn {
                    break;
                }
                evidence.push(s);
                left -= s.len();
                per_turn -= s.len();
            }
            evidence.extend(first);
            evidence.reverse();
            let answer = clip(&t.answer, left.min(3000));
            left -= answer.len();
            rows.push(json!({"question":clip(&t.question,if rows.len()<3{8000}else{1000}),"origin":t.origin,"observations":evidence,"answer":answer}));
        }
        rows.reverse();
        Value::Array(rows)
    }
}

pub(super) fn observation(f: &Value, output: &str) -> String {
    let name = f["name"].as_str().unwrap_or("");
    if name == "read_source" {
        return "Attached file request. Ask permission again to read it.".into();
    }
    let args = f["arguments"].as_str().unwrap_or("");
    let v = serde_json::from_str::<Value>(output).unwrap_or_default();
    let summary = if let Some(e) = v["error"].as_str() {
        format!("Error · {e}")
    } else if let Some(rows) = v["results"].as_array()
        && rows.first().is_some_and(|r| r["address"].is_string())
    {
        let mut lines = vec![format!("{} matches", rows.len())];
        for r in rows.iter().take(5) {
            let callers = r["users"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s["function"].as_str())
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(format!(
                "{} {} {} · {} refs {}",
                r["kind"].as_str().unwrap_or(""),
                r["address"].as_str().unwrap_or(""),
                clip(r["text"].as_str().unwrap_or(""), 75),
                r["reference_count"],
                callers
            ));
        }
        lines.join("\n")
    } else if let Some(rows) = v["results"].as_array() {
        format!(
            "{} results on this page · {}",
            rows.len(),
            clip(output, 850)
        )
    } else if let Some(entry) = v["entry"].as_str() {
        format!(
            "{} at {entry} · {} lines · {} · {}",
            v["name"],
            v["total_lines"],
            clip(&v["calls"].to_string(), 300),
            clip(&v["lines"].to_string(), 540)
        )
    } else {
        clip(output, 900).to_owned()
    };
    format!("{name} {} → {}", clip(args, 256), clip(&summary, 980))
}

impl Run {
    // Repeated immutable queries with identical arguments rarely help. Compare
    // normalized JSON and include the implicit cursor and discovery state.
    pub fn duplicate(&mut self, name: &str, raw: &str, d: &Document) -> bool {
        if self.investigation.is_some()
            || !matches!(
                name,
                "lookup_address"
                    | "find_symbol"
                    | "find_string"
                    | "find_function"
                    | "references"
                    | "assembly"
                    | "data"
                    | "instructions"
                    | "ssa"
                    | "cfg"
                    | "types"
                    | "callers"
                    | "callees"
                    | "index_page"
                    | "reference_page"
                    | "compare_functions"
                    | "behavior_search"
                    | "decompile"
            )
        {
            return false;
        }
        let Ok(mut args) = serde_json::from_str::<Value>(raw) else {
            return false;
        };
        if !args.is_object() {
            return false;
        }
        if args["offset"] == 0 {
            args.as_object_mut().unwrap().remove("offset");
        }
        if !name.starts_with("find_")
            && args.get("query").is_none()
            && args.get("addresses").is_none()
            && args.get("address").is_none()
        {
            args["address"] = json!(hex(d.position.address));
        }
        let key = format!("{name} {args} {} {}", d.analysis.finished, d.book.revision);
        !self.seen.insert(key)
    }
}
