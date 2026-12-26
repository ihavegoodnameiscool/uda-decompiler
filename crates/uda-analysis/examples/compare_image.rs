//! Compare listings from the same linked image by virtual address.
//! Pass an image, Hex-Rays C export, previous JSONL snapshot (or - for first run) and output directory.
#[path = "../benchmarks/metrics.rs"]
mod metrics;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, io::Write, path::PathBuf};
use uda_analysis::Session;
use uda_core::Image;

fn reference(text: &str) -> BTreeMap<u64, String> {
    let mut map = BTreeMap::new();
    for chunk in text.split("//----- (").skip(1) {
        let Some((header, body)) = chunk.split_once('\n') else {
            continue;
        };
        let Some(address) = header
            .split_once(')')
            .and_then(|(a, _)| u64::from_str_radix(a, 16).ok())
        else {
            continue;
        };
        let Some((body, _)) = body.split_once("\n}") else {
            continue;
        };
        if body.contains('{') {
            assert!(
                map.insert(address, format!("{}\n}}", body.trim()))
                    .is_none()
            );
        }
    }
    map
}

// Count only explicit, non-variadic formals. Nested function pointer
// parameter lists can contain commas of their own.
fn arity(text: &str) -> Option<usize> {
    let (head, _) = text.split_once('{')?;
    let (_, params) = head.split_once('(')?;
    let (params, _) = params.rsplit_once(')')?;
    if params.contains("...") || params.contains("/* x8 */") {
        return None;
    }
    if matches!(params.trim(), "" | "void") {
        return Some(0);
    }
    let mut count = 1;
    let mut depth = 0usize;
    for c in params.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.checked_sub(1)?,
            ',' if depth == 0 => count += 1,
            _ => {}
        }
    }
    (depth == 0).then_some(count)
}

// Compare only unambiguous formal positions. IDA is a peer here, not ground truth.
fn formal_classes(text: &str) -> Option<Vec<Option<&'static str>>> {
    if arity(text)? == 0 {
        return Some(vec![]);
    }
    let params = text
        .split_once('{')?
        .0
        .split_once('(')?
        .1
        .rsplit_once(')')?
        .0;
    if params.contains(['(', ')', '[', ']', '/']) {
        return None;
    }
    Some(
        params
            .split(',')
            .map(|p| {
                if p.contains('*') {
                    return Some("pointer");
                }
                let mut words = p
                    .split_whitespace()
                    .filter(|s| !matches!(*s, "const" | "volatile" | "signed" | "unsigned"));
                let kind = words.next()?;
                match kind {
                    "__int64" | "u64" | "i64" | "uint64_t" | "int64_t" => Some("integer64"),
                    "__int32" | "int" | "u32" | "i32" | "uint32_t" | "int32_t" => Some("integer32"),
                    "__int16" | "short" | "u16" | "i16" => Some("integer16"),
                    "__int8" | "char" | "u8" | "i8" => Some("integer8"),
                    "double" | "f64" => Some("float64"),
                    "float" | "f32" => Some("float32"),
                    _ => None,
                }
            })
            .collect(),
    )
}

#[test]
fn excludes_opaque_formals() {
    assert_eq!(
        formal_classes("int f(unsigned __int64 a, char *s, unknown x) {"),
        Some(vec![Some("integer64"), Some("pointer"), None])
    );
    assert_eq!(formal_classes("int f(int (*cb)(int,int), int n) {"), None);
    assert_eq!(formal_classes("int f(int n, ...) {"), None);
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let [image, export, previous, out]: [PathBuf; 4] = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .collect::<Vec<_>>()
        .try_into()
        .expect("image reference.c previous.jsonl out-dir");
    let bytes = fs::read(image)?;
    let im = Image::parse(&bytes)?;
    let session = Session::new(&im)?;
    let reference = reference(&fs::read_to_string(export)?);
    let mut prior = BTreeMap::new();
    let first = previous == std::path::Path::new("-");
    let baseline = if first {
        String::new()
    } else {
        fs::read_to_string(previous)?
    };
    for l in baseline.lines() {
        let v: Value = serde_json::from_str(l)?;
        if let Some(digest) = v["sha256"].as_str() {
            assert_eq!(digest, im.info().sha256);
        }
        assert!(
            prior
                .insert(v["a"].as_u64().ok_or("missing address")?, v)
                .is_none()
        );
    }
    fs::create_dir_all(&out)?;
    let mut snapshot = fs::File::create(out.join("current.jsonl"))?;
    // Include unmatched addresses. The IDA intersection alone can
    // otherwise hide a regression in an existing partial listing.
    let mut partials = fs::File::create(out.join("partials.csv"))?;
    writeln!(
        partials,
        "Address,Previous,Current,Explicit frame,Unproven entry,Unavailable after call,Unknown flags,Unspecified results or inputs,Incomplete calls,Unresolved jump"
    )?;
    let mut modes: [BTreeMap<String, usize>; 2] = Default::default();
    let mut cases = vec![];
    let mut missed = vec![];
    let mut totals = [
        metrics::Metrics::default(),
        metrics::Metrics::default(),
        metrics::Metrics::default(),
    ];
    let mut excess = [0usize; 2];
    let mut common = 0;
    let mut typed = 0;
    let mut type_matches = [0usize; 2];
    let mut agree = [0; 2];
    for f in session.functions() {
        let addr = f.address;
        let d = session.decompile(addr)?;
        let old = if first {
            json!({"text":d.pseudocode,"r":d.rendering})
        } else {
            prior.remove(&addr).ok_or("baseline address mismatch")?
        };
        *modes[0]
            .entry(old["r"].as_str().unwrap_or("unknown").into())
            .or_default() += 1;
        *modes[1].entry(format!("{:?}", d.rendering)).or_default() += 1;
        let before = old["text"].as_str().ok_or("baseline listing missing")?;
        let now = &d.pseudocode;
        writeln!(
            snapshot,
            "{}",
            json!({"sha256":im.info().sha256,"a":addr,"text":now,"r":d.rendering,"calls":d.call_inputs,"warn":d.graph.warnings})
        )?;
        if old["r"] == "PartialSsa" || d.rendering == uda_analysis::Rendering::PartialSsa {
            use uda_analysis::ssa::Op;
            let values = d.ssa.as_ref().map_or(&[][..], |s| s.values.as_slice());
            let frame = values
                .iter()
                .any(|v| matches!(v.op, Op::Input) && v.location == "sp");
            let mut entry = vec![];
            let mut lost = vec![];
            let mut flags = vec![];
            let mut unspecified = vec![];
            for v in values {
                let label = || format!("{}@{:#x}", v.location, v.address);
                match v.op {
                    Op::Unknown if v.location.starts_with("flag_") => flags.push(label()),
                    Op::Unknown if v.clobbered => lost.push(label()),
                    Op::Unknown
                        if !frame && (d.abi.preserved(&v.location) || v.location == "x30") =>
                    {
                        entry.push(v.location.as_str())
                    }
                    Op::UnspecifiedResult | Op::UnspecifiedEntry => unspecified.push(label()),
                    _ => {}
                }
            }
            let open = d
                .call_inputs
                .iter()
                .filter(|c| c.partial)
                .map(|c| format!("{}@{:#x}", c.partial_reason.unwrap_or("unknown"), c.address))
                .collect::<Vec<_>>();
            writeln!(
                partials,
                "{addr:#x},{},{:?},{frame},{},{},{},{},{},{}",
                old["r"].as_str().unwrap_or("unknown"),
                d.rendering,
                entry.join(" "),
                lost.join(" "),
                flags.join(" "),
                unspecified.join(" "),
                open.join(" "),
                d.ssa
                    .iter()
                    .flat_map(|s| &s.blocks)
                    .filter_map(|b| match b.exit {
                        uda_analysis::ssa::Exit::Indirect { pc, .. } => Some(format!("{pc:#x}")),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            )?;
        }
        let Some(ida) = reference.get(&addr) else {
            missed.push(format!("{addr:#x}"));
            continue;
        };
        let tags = d
            .ssa
            .as_ref()
            .map(|s| s.enum_candidates())
            .unwrap_or_default();
        let views = [before, now, ida.as_str()];
        let counts = views.map(metrics::count);
        for (sum, m) in totals.iter_mut().zip(&counts) {
            sum.add(m);
        }
        for (x, m) in excess.iter_mut().zip(&counts) {
            *x += m.gotos.saturating_sub(counts[2].gotos);
        }
        let mut args = views.map(arity);
        if old["r"] == "Registers" || matches!(d.rendering, uda_analysis::Rendering::Registers) {
            args = [None; 3];
        }
        let mut type_differs = false;
        if let [Some(a), Some(b), Some(c)] = args {
            if a == b
                && b == c
                && let [Some(old), Some(new), Some(peer)] = views.map(formal_classes)
            {
                for ((x, y), z) in old.into_iter().zip(new).zip(peer) {
                    if let (Some(x), Some(y), Some(z)) = (x, y, z) {
                        typed += 1;
                        type_matches[0] += usize::from(x == z);
                        type_matches[1] += usize::from(y == z);
                        type_differs |= y != z;
                    }
                }
            }
            common += 1;
            agree[0] += usize::from(a == c);
            agree[1] += usize::from(b == c);
        }
        cases.push(json!({"previous_mode":old["r"],"type_differs":type_differs,"tags":tags,"address":format!("{addr:#x}"),"mode":d.rendering,"code":views,"metrics":counts,"args":args,"changed":before.trim()!=now.trim()}));
    }
    assert!(prior.is_empty() && !cases.is_empty());
    let summary = json!({"rendering_all":modes,"typed_formals":typed,"type_matches":type_matches,"excess_gotos":excess,"tag_candidates":cases.iter().filter_map(|x|x["tags"].as_object()).map(|t|t.len()).sum::<usize>(),"sha256":im.info().sha256,"matched":cases.len(),"uda_only":missed,"ida_only_count":reference.len()-cases.len(),"columns":["Previous UDA","Current UDA","IDA"],"metrics":totals,"arity_compared":common,"arity_agreement":agree,"changed":cases.iter().filter(|x|x["changed"]==true).count()});
    fs::write(
        out.join("summary.json"),
        serde_json::to_string_pretty(&summary)?,
    )?;
    let payload = json!({"summary":summary,"cases":cases})
        .to_string()
        .replace('<', "\\u003c");
    fs::write(
        out.join("compare.html"),
        include_str!("../benchmarks/image.html").replace("__DATA__", &payload),
    )?;
    println!("{summary}");
    Ok(())
}

#[test]
fn nested_params_and_incomplete_exports() {
    assert_eq!(arity("int f(int (*cb)(int,int), int n) {"), Some(2));
    assert_eq!(arity("int f(int n, ...) {"), None);
    assert_eq!(arity("int f(void) {"), Some(0));
    assert_eq!(arity("int f(int (*cb)(int, int) {"), None);
    assert_eq!(
        reference("//----- (00000001) ----\nvoid f()\n{\n}\n//----- (2) ---\nfailed").len(),
        1
    );
}
