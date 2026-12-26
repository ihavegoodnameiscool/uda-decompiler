//! Fixed, source-labelled ARM64 corpus. See docs/quality.md for the protocol.
//! Never execute the input image. The optional loop check compiles only
//! listings matching the exact generated walk fixture grammar.
#[path = "../benchmarks/interpreter.rs"]
mod interpreter;
#[path = "../benchmarks/metrics.rs"]
mod metrics;
use serde_json::json;
use std::{collections::BTreeMap, fmt::Write, fs, path::Path, process::Command, time::Instant};
use uda_analysis::{Rendering, Session, ssa::Type};
use uda_core::Image;

const N: usize = 864;
const DEV: [&str; 9] = [
    "row", "chain", "relay", "member", "derived", "choice", "lanes", "offset", "mask",
];
const HELD: [&str; 3] = ["bucket", "window", "walk"];
fn run(dir: &Path, tool: &str, args: &[&str]) {
    assert!(
        Command::new(tool)
            .current_dir(dir)
            .args(args)
            .status()
            .unwrap()
            .success(),
        "{tool}"
    );
}
fn build(dir: &Path, held: bool, opt: &str) {
    fs::create_dir_all(dir).unwrap();
    let mut c = String::from(
        "typedef unsigned long U; typedef struct { U a,b,c,d; } Row;\n#define F __attribute__((noinline,used)) U\n",
    );
    let mut cpp = String::from(
        "using U=unsigned long; struct Base { U a,b; }; struct Child:Base { U c,d; }; struct Slice { U* data; U n; };\n#define F extern \"C\" __attribute__((noinline,used)) U\n",
    );
    let mut rs = String::from("#![no_std]\n");
    for i in 0..N {
        let k = 3 + 2 * i;
        let m = 1 + i % 7;
        let j = i % 4;
        let a = ["a", "b", "c", "d"][j];
        let b = ["c", "d", "a", "b"][j];
        let op = ["+", "^", "-", "|"][i / 4 % 4];
        if held {
            writeln!(c,"F bucket{i}(Row* rows,U x){{Row* p=rows+((x>>{m})&3);return (p->{a} {op} p->{b})+x*{k};}}").unwrap();
            writeln!(
                cpp,
                "F window{i}(const Slice* s,U x){{if(x>=s->n)return x^{k};return s->data[x]+{k};}}"
            )
            .unwrap();
            writeln!(rs,"#[unsafe(no_mangle)] pub unsafe extern \"C\" fn walk{i}(p:*const u64,x:u64)->u64{{let mut n=x&{m};let mut v=x;while n>0{{n-=1;v=v.wrapping_add(unsafe{{*p.add(n as usize)}})^{k};}}v}}").unwrap();
        } else {
            writeln!(
                c,
                "F row{i}(Row* p,U x){{return (p->{a} {op} p->{b})+x*{k};}}
F chain{i}(U** p,U x){{return (*p)[{j}]+x*{k};}}
F relay{i}(U** p,U x){{return chain{i}(p,x^{k})+{m};}}"
            )
            .unwrap();
            writeln!(
                cpp,
                "F member{i}(const Base* p,U x){{return (p->a {op} p->b)^(x+{k});}}
F derived{i}(const Child* p,U x){{return member{i}(p,x)+p->c*{k}+p->d;}}
F choice{i}(const Child* p,long x){{return (x<-{k} ? p->c:p->a)+{m};}}"
            )
            .unwrap();
            writeln!(rs,"#[unsafe(no_mangle)] pub unsafe extern \"C\" fn lanes{i}(p:*const u64,x:u64)->u64{{unsafe{{(*p.add(((x>>{m})&7)as usize)).wrapping_add({k})}}}}
#[unsafe(no_mangle)] pub unsafe extern \"C\" fn offset{i}(p:*const *const u64,x:u64)->u64{{unsafe{{(*(*p).add({j})).wrapping_sub(x)^{k}}}}}
#[unsafe(no_mangle)] pub unsafe extern \"C\" fn mask{i}(p:*const u64,x:u64)->u64{{let y=unsafe{{*p.add({j})}};if x<{k}{{y^x}}else{{y.wrapping_mul({k})}}}}").unwrap();
        }
    }
    for (name, src) in [("rows.c", c), ("layout.cpp", cpp), ("lanes.rs", rs)] {
        fs::write(dir.join(name), src).unwrap();
    }
    let flag = format!("-O{opt}");
    run(dir, "clang", &[&flag, "-c", "rows.c"]);
    run(
        dir,
        "clang++",
        &[&flag, "-fno-exceptions", "-c", "layout.cpp"],
    );
    run(
        dir,
        "rustc",
        &[
            "--edition=2024",
            "--crate-type=lib",
            "--emit=obj",
            "-Cpanic=abort",
            "-Cdebug-assertions=no",
            &format!("-Copt-level={opt}"),
            "lanes.rs",
        ],
    );
    run(
        dir,
        "clang",
        &[
            "-dynamiclib",
            "rows.o",
            "layout.o",
            "lanes.o",
            "-Wl,-unexported_symbol,*",
            "-o",
            "named",
        ],
    );
    fs::copy(dir.join("named"), dir.join("sample")).unwrap();
    run(dir, "strip", &["-x", "sample"]);
}
fn expected(name: &str, i: usize, x: u64, data: &[u64]) -> u64 {
    let k = 3 + 2 * i as u64;
    let m = 1 + i % 7;
    let j = i % 4;
    let op = |a: u64, b: u64| match i / 4 % 4 {
        0 => a.wrapping_add(b),
        1 => a ^ b,
        2 => a.wrapping_sub(b),
        _ => a | b,
    };
    let member = op(data[0], data[1]) ^ x.wrapping_add(k);
    match name {
        "row" | "bucket" => {
            let start = if name == "row" {
                0
            } else {
                ((x >> m) & 3) as usize * 4
            };
            op(data[start + j], data[start + (j ^ 2)]).wrapping_add(x.wrapping_mul(k))
        }
        "chain" => data[j].wrapping_add(x.wrapping_mul(k)),
        "relay" => data[j]
            .wrapping_add((x ^ k).wrapping_mul(k))
            .wrapping_add(m as u64),
        "member" => member,
        "derived" => member
            .wrapping_add(data[2].wrapping_mul(k))
            .wrapping_add(data[3]),
        "choice" => (if (x as i64) < -(k as i64) {
            data[2]
        } else {
            data[0]
        })
        .wrapping_add(m as u64),
        "lanes" => data[((x >> m) & 7) as usize].wrapping_add(k),
        "offset" => data[j].wrapping_sub(x) ^ k,
        "mask" => {
            if x < k {
                data[j] ^ x
            } else {
                data[j].wrapping_mul(k)
            }
        }
        "window" => {
            if x >= 8 {
                x ^ k
            } else {
                data[x as usize].wrapping_add(k)
            }
        }
        "walk" => (0..x & m as u64)
            .rev()
            .fold(x, |v, n| v.wrapping_add(data[n as usize]) ^ k),
        _ => unreachable!(),
    }
}
// For these two-argument fixtures only. Count explicit pointer syntax,
// leaving missing bodies and nonstandard prototypes in the denominator.
fn reference(dir: &Path, held: bool) {
    let bytes = fs::read(dir.join("named")).unwrap();
    let image = Image::parse(&bytes).unwrap();
    let sess = Session::new(&image).unwrap();
    let labels: BTreeMap<_, _> = sess
        .functions()
        .map(|f| (f.name.clone(), f.address))
        .collect();
    let export = fs::read_to_string(dir.join("reference.c")).unwrap();
    let mut prototypes = BTreeMap::new();
    for body in export.split("//----- (").skip(1) {
        let addr = u64::from_str_radix(body.split_once(')').unwrap().0, 16).unwrap();
        let Some((_, args)) = body.lines().nth(1).unwrap().split_once('(') else {
            continue;
        };
        let args = args
            .trim_end_matches(')')
            .split(',')
            .map(|arg| arg.matches('*').count())
            .collect::<Vec<_>>();
        assert!(prototypes.insert(addr, args).is_none());
    }
    let families: &[&str] = if held { &HELD } else { &DEV };
    let mut rows = Vec::new();
    for &name in families {
        let mut stats = [0usize; 5];
        for i in 0..N {
            let addr = labels[&format!("_{name}{i}")];
            if let Some(args) = prototypes.get(&addr) {
                stats[0] += 1;
                stats[1] += usize::from(args.first().is_some_and(|&n| n > 0));
                stats[2] += usize::from(args.get(1).is_some_and(|&n| n > 0));
                stats[3] += usize::from(args.len() == 2);
                stats[4] += usize::from(args.first() == Some(&2));
            }
        }
        rows.push(json!({"family":name,"matched":stats[0],"pointer":stats[1],"false_pointer":stats[2],"arity":stats[3],"deep":stats[4]}));
    }
    let sample = fs::read(dir.join("sample")).unwrap();
    println!(
        "{}",
        json!({"path":dir,"sha256":Image::parse(&sample).unwrap().info().sha256,"rows":rows})
    );
}
fn measure(dir: &Path, held: bool) {
    let bytes = fs::read(dir.join("named")).unwrap();
    let image = Image::parse(&bytes).unwrap();
    let sess = Session::new(&image).unwrap();
    let labels: BTreeMap<_, _> = sess
        .functions()
        .map(|f| (f.name.clone(), f.address))
        .collect();
    let families: &[&str] = if held { &HELD } else { &DEV };
    for mode in ["named", "sample"] {
        let bytes = fs::read(dir.join(mode)).unwrap();
        let image = Image::parse(&bytes).unwrap();
        let start = Instant::now();
        let session = Session::new(&image).unwrap();
        let mut programs = BTreeMap::new();
        let mut rows = vec![];
        let mut totals = metrics::Metrics::default();
        let mut cases = vec![];
        let mut output = String::new();
        for &name in families {
            let mut stats = [0usize; 8];
            for i in 0..N {
                let addr = labels[&format!("_{name}{i}")];
                let d = session.decompile(addr).unwrap();
                assert_eq!(d.graph.function.address, addr);
                if mode == "sample" {
                    assert!(d.graph.function.symbol.is_none());
                }
                totals.add(&metrics::count(&d.pseudocode));
                stats[0] += usize::from(d.rendering == Rendering::Ssa);
                if let Some(s) = d.ssa {
                    let params = s
                        .inputs
                        .iter()
                        .map(|&id| s.values[id].ty)
                        .collect::<Vec<_>>();
                    stats[1] += usize::from(matches!(params.first(), Some(Type::Pointer { .. })));
                    stats[2] += usize::from(matches!(params.get(1), Some(Type::Pointer { .. })));
                    stats[3] += usize::from(params.len() == 2);
                    stats[4] += usize::from(
                        matches!(params.get(1), Some(Type::Signed(64))) && name == "choice"
                            || matches!(params.get(1), Some(Type::Unsigned(64)))
                                && name != "choice",
                    );
                    stats[5] += usize::from(
                        s.inputs
                            .first()
                            .is_some_and(|id| s.records.contains_key(id)),
                    );
                    stats[6] +=
                        usize::from(d.pseudocode.lines().next().unwrap().contains("ptr<ptr"));
                    // Check both physical field positions, access widths and
                    // direction. A pointer tag alone earns no layout credit.
                    if name == "bucket"
                        && let Some(r) = s.inputs.first().and_then(|id| s.records.get(id))
                    {
                        let slot = (i % 4) as u64;
                        let exact = [slot, slot ^ 2].iter().all(|&n| {
                            r.fields
                                .iter()
                                .any(|f| f.offset == n * 8 && f.bits == 64 && f.read && !f.written)
                        });
                        stats[7] +=
                            usize::from(r.stride == Some(32) && r.fields.len() == 2 && exact);
                    }
                    cases.push((addr, i, name));
                    assert!(programs.insert(addr, s).is_none());
                }
                if mode == "sample" {
                    writeln!(output,"{}",json!({"a":addr,"sha256":image.info().sha256,"r":d.rendering,"text":d.pseudocode})).unwrap();
                }
            }
            rows.push(json!({"family":name,"full":stats[0],"pointer":stats[1],"false_pointer":stats[2],"arity":stats[3],"signedness":stats[4],"records":stats[5],"deep":stats[6],"exact_bucket_layout":stats[7]}));
        }
        let elapsed = start.elapsed().as_secs_f64();
        if mode == "sample" {
            fs::write(dir.join("snapshot.jsonl"), output).unwrap();
        }
        let mut checked = 0;
        let mut unsupported = 0;
        let mut failed = 0;
        for (addr, i, name) in cases {
            let k = 3 + i as u64 * 2;
            let data = std::array::from_fn::<_, 16, _>(|j| {
                k.wrapping_mul(0x123456789abcdef).rotate_left(j as u32 * 3)
            });
            let mut mem = BTreeMap::new();
            for (j, &v) in data.iter().enumerate() {
                interpreter::store(&mut mem, 0x2000 + j as u64 * 8, 64, v);
            }
            interpreter::store(&mut mem, 0x1000, 64, 0x2000);
            interpreter::store(&mut mem, 0x1008, 64, 8);
            let p = if matches!(name, "chain" | "relay" | "offset" | "window") {
                0x1000
            } else {
                0x2000
            };
            for x in [0, 1, 7, k - 1, k, u64::MAX - k, u64::MAX, 1 << 63] {
                let result = std::panic::catch_unwind(|| {
                    interpreter::run(&programs, addr, &[p, x], &mut mem.clone(), 0)
                });
                match result {
                    Ok(v) if v == expected(name, i, x, &data) => checked += 1,
                    Ok(_) => failed += 1,
                    Err(_) => unsupported += 1,
                }
            }
        }
        println!(
            "{}",
            json!({"path":dir,"mode":mode,"sha256":image.info().sha256,"seconds":elapsed,"functions":N*families.len(),"metrics":totals,"rows":rows,"checked":checked,"unsupported":unsupported,"failed":failed})
        );
        assert_eq!(failed, 0);
        assert_eq!(
            checked,
            8 * N * families.len(),
            "missing or unsupported checks"
        );
    }
}
// Only accept the exact generated walk grammar before compiling listings.
// No image strings, function names or unvalidated text enter the compiler.
fn check_walk_listings(dir: &Path) {
    let named = fs::read(dir.join("named")).unwrap();
    let image = Image::parse(&named).unwrap();
    let labels = Session::new(&image).unwrap();
    let sample = fs::read(dir.join("sample")).unwrap();
    let stripped = Image::parse(&sample).unwrap();
    let session = Session::new(&stripped).unwrap();
    let mut source = String::from(
        "#include <tuple>\n#include <cstdint>\nusing bits64=uint64_t; using u32=uint32_t;\ntemplate<typename T>using ptr=const T*;\n",
    );
    let mut checks = String::new();
    let mut loops = 0usize;
    for i in 0..N {
        let mask = 1 + i % 7;
        if mask == 1 {
            continue;
        }
        let key = 3 + 2 * i;
        let addr = labels.resolve(Some(&format!("_walk{i}"))).unwrap();
        let listing = session.decompile(addr).unwrap().pseudocode;
        let name = format!("sub_{addr:x}");
        let seeds = [
            format!("((arg2 & {mask}) << 3)"),
            format!("((arg2 << 3) & {})", mask * 8),
        ];
        let valid = ["arg2", "u32(arg2)"].iter().any(|arg| {
            seeds.iter().any(|seed| {
                listing
                    == format!(
                        "bits64 {name}(ptr<bits64> arg1, bits64 arg2) {{
    bits64 byte_offset;
    bits64 merged;
    if (({arg} & {mask}) == 0) return arg2;
    (byte_offset, merged) = ({seed}, arg2);
    do {{
        merged = (arg1[(byte_offset - 8) >> 3] + merged) ^ {key};
        byte_offset -= 8;
    }} while (byte_offset != 0);
    return merged;
}}
"
                    )
            })
        });
        assert!(valid, "unexpected listing for walk{i}\n{listing}");
        source.push_str(&listing.replace(
            "(byte_offset, merged) = (",
            "std::tie(byte_offset, merged) = std::make_tuple(",
        ));
        writeln!(checks, "if (!test({name}, {mask}, {key})) return 1;").unwrap();
        loops += 1;
    }
    source.push_str(
        r#"
bool test(bits64 (*walk)(ptr<bits64>,bits64), bits64 mask, bits64 key) {
    bits64 data[8];
    for(bits64 n=0;n<8;n++) data[n]=(key+n)*0x9e3779b97f4a7c15ULL;
    for(bits64 n=0;n<256;n++) {
        bits64 x=n<128?n:~n, expected=x;
        for(bits64 j=x&mask;j>0;j--) expected=(expected+data[j-1])^key;
        if(walk(data,x)!=expected) return false;
    }
    return true;
}
int main() {
"#,
    );
    source.push_str(&checks);
    source.push_str("}\n");
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("loops.cpp"), source).unwrap();
    run(
        tmp.path(),
        "clang++",
        &["-std=c++17", "-O0", "loops.cpp", "-o", "check"],
    );
    assert!(
        Command::new(tmp.path().join("check"))
            .status()
            .unwrap()
            .success()
    );
    println!(
        "{}",
        json!({"sha256":stripped.info().sha256,"loops":loops,"checked_listings":loops*256})
    );
}

fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    let held = match args[2].as_str() {
        "dev" => false,
        "holdout" => true,
        _ => panic!("expected dev or holdout"),
    };
    if args[3] == "check-loops" {
        assert!(held, "check-loops requires the holdout split");
        return check_walk_listings(&Path::new(&args[1]).join("holdout/s"));
    }
    for opt in ["2", "s"] {
        let dir = Path::new(&args[1]).join(&args[2]).join(opt);
        match args[3].as_str() {
            "build" => build(&dir, held, opt),
            "measure" => measure(&dir, held),
            "reference" => reference(&dir, held),
            _ => panic!("expected build, measure, reference or check-loops"),
        }
    }
}
