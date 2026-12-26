//! Build stripped ARM64 Mach-O workloads without running the generated code.
//! cargo run --release -p uda-analysis --example mixed -- target/mixed
use std::{fmt::Write, fs, path::Path, process::Command};
fn run(dir: &Path, tool: &str, args: &[&str]) {
    assert!(
        Command::new(tool)
            .current_dir(dir)
            .args(args)
            .status()
            .unwrap()
            .success(),
        "{tool} failed"
    );
}
fn main() {
    let root = std::env::args_os().nth(1).expect("output directory");
    for (opt, level) in [("O2", "2"), ("Os", "s")] {
        let dir = Path::new(&root).join(opt);
        fs::create_dir_all(&dir).unwrap();
        let mut c = String::from("typedef unsigned long U; typedef struct {U ok,value;} Pair;\n");
        let mut cpp = String::from("using U=unsigned long;struct Base{virtual U step(U)=0;};\n");
        let mut rs = String::from("fn main(){let mut a=std::hint::black_box(27u64);\n");
        let mut defs = String::new();
        for i in 1..=96 {
            let k = i * 17 + 3;
            writeln!(
                c,
                r#"
__attribute__((noinline)) Pair pair{i}(U n,U x){{
 if ((x&{i})==0) return (Pair){{0,n}};
 return (Pair){{1,x*{k}+n}};
}}
U scan{i}(U n,U x){{
 for(U j=0;j<(n&31);j++) {{
  Pair p=pair{i}(j,x);
  if(!p.ok){{x+={k};continue;}}
  for(U t=0;t<(x&7);t++){{if((p.value^t)==n) return t; x+=p.value^t;}}
  if(x=={i})break;
 }}return x;
}}"#
            )
            .unwrap();
            writeln!(
                cpp,
                r#"
struct D{i}:Base{{U step(U a) override {{return a*{k}+{i};}}}};
__attribute__((noinline)) U visit{i}(Base& obj,U x){{
 switch(x&7){{case 0:case 3:x+=obj.step(x);break;
 case 1:case 5:return obj.step(x^{k});
 case 2:x*=3;break;case 4:x^={i};break;default:x+={k};}}
 return obj.step(x+{i});
}}
extern "C" U apply{i}(U x){{D{i} d;return visit{i}(d,x);}}"#
            )
            .unwrap();
            writeln!(
                defs,
                r#"
unsafe extern "C" {{fn apply{i}(x:u64)->u64; fn scan{i}(x:u64,y:u64)->u64;}}
#[inline(never)] fn fold{i}(x:u64)->Option<u64>{{
 let y=unsafe{{scan{i}(x,apply{i}(x))}};
 if y&{k}==0{{None}}else{{Some(y.rotate_left({i})^x)}}
}}"#
            )
            .unwrap();
            writeln!(rs, "a=fold{i}(a).unwrap_or(a.wrapping_add({k}));").unwrap();
        }
        rs.push_str("std::hint::black_box(a);}\n");
        rs.push_str(&defs);
        for (file, contents) in [("scan.c", c), ("visit.cpp", cpp), ("driver.rs", rs)] {
            fs::write(dir.join(file), contents).unwrap();
        }
        let flag = format!("-{opt}");
        run(&dir, "clang", &[&flag, "-c", "scan.c"]);
        run(
            &dir,
            "clang++",
            &[
                &flag,
                "-std=c++17",
                "-fno-rtti",
                "-fno-exceptions",
                "-c",
                "visit.cpp",
            ],
        );
        run(
            &dir,
            "rustc",
            &[
                "--edition=2024",
                "-C",
                &format!("opt-level={level}"),
                "-C",
                "link-arg=scan.o",
                "-C",
                "link-arg=visit.o",
                "driver.rs",
                "-o",
                "sample",
            ],
        );
        run(&dir, "strip", &["-x", "sample"]);
        let stripped = dir.join("stripped");
        fs::create_dir_all(&stripped).unwrap();
        fs::copy(dir.join("sample"), stripped.join("sample")).unwrap();
        run(&stripped, "strip", &["sample"]);
    }
}
