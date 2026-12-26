//! Compare freshly compiled test programs. IDA and a previous UDA CLI are
//! optional local comparators. The library does not depend on either.
#[path = "../benchmarks/quality.rs"]
mod quality;
use serde_json::json;
use std::{fs, path::PathBuf};

const USAGE: &str = "quality [--target TRIPLE] [--ida /absolute/path/to/idat] [--baseline-uda PATH] [--report PATH.html] [--listings PATH.json]";

fn main() {
    let mut target = quality::host();
    let (mut ida, mut baseline, mut listings, mut report) = (None, None, None, None);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut path = || PathBuf::from(args.next().expect(USAGE));
        match arg.as_str() {
            "--listings" => listings = Some(path()),
            "--report" => report = Some(path()),
            "--baseline-uda" => baseline = Some(path()),
            "--target" => target = args.next().expect(USAGE),
            "--ida" => ida = Some(path().canonicalize().expect("IDA executable")),
            "--help" => {
                println!("{USAGE}");
                return;
            }
            _ => panic!("{USAGE}"),
        }
    }
    let scores = quality::suite(&target, ida.as_deref(), baseline.as_deref());
    quality::check(&scores);
    let summary = json!({"corpus":8,"target":target,"scores":scores});
    if listings.is_some() || report.is_some() {
        let mut cases = Vec::new();
        for score in &scores {
            for s in &score.samples {
                let view = |text: &str| json!({"code":text.trim(),"metrics":quality::metrics::count(text)});
                let (prefix, source) = if s.name.starts_with("cpp_") {
                    (
                        format!("extern \"C\" unsigned {}(", s.name),
                        include_str!("../benchmarks/locals.cpp"),
                    )
                } else {
                    (
                        format!("pub extern \"C\" fn {}(", s.name),
                        include_str!("../benchmarks/corpus.rs"),
                    )
                };
                let source = source
                    .split_once(&prefix)
                    .unwrap()
                    .1
                    .split_once("\n}")
                    .unwrap()
                    .0;
                let source = format!("{prefix}{source}\n}}");
                let source = if s.name.ends_with("_slot") {
                    let alias = include_str!("../benchmarks/corpus.rs")
                        .lines()
                        .find(|line| line.starts_with("type Callback ="))
                        .unwrap();
                    format!("{alias}\n{source}")
                } else {
                    source
                };
                cases.push(json!({"name":s.name,"source":source,"opt":score.opt,"address":format!("{:#x}",s.address),"uda":view(&s.uda),"ida":s.ida.as_deref().map(view),"before":s.baseline.as_deref().map(view),"unknown_targets":s.unknown_targets}));
            }
        }
        let data = json!({"summary":summary,"cases":cases});
        if let Some(path) = listings {
            fs::write(path, serde_json::to_vec_pretty(&data).unwrap()).unwrap();
        }
        if let Some(path) = report {
            let safe = data
                .to_string()
                .replace('<', "\\u003c")
                .replace('>', "\\u003e")
                .replace('&', "\\u0026");
            let html = include_str!("../benchmarks/compare.html").replace("__DATA__", &safe);
            fs::write(path, html).unwrap();
        }
    }
    println!("{}", serde_json::to_string_pretty(&summary).unwrap());
}
