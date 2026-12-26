use super::recover;
use std::{fs, process::Command};

const LAZY: &str = "unsigned sample(unsigned x) {
    if (x != 0) {
        signed int status = visit(x);
        if (status == 0) return 42;
    }
    return 0;
}
";
const EXIT: &str = "unsigned sample(unsigned x) {
    unsigned int y;
    if (x & 1) {
        y = visit(x);
    } else {
        y = visit(x+1);
        if (x & 2) {
            y += visit(x+2);
        }
    }
    return y;
}
";
const FALLBACK: &str = "unsigned sample(unsigned x) {
    unsigned int y;
    if (x != 0) {
        y = visit(x);
        if (y != 0) {
            y = visit(x+1);
            goto loc_1;
        }
    }
    y = 7;
loc_1:
    return y;
}
";
const REFRESH: &str = "unsigned sample(unsigned x) {
    unsigned long long base = (unsigned long long)&words[0];
    unsigned long long field;
    field = (*(unsigned long long *)(base + 8));
    if (x != 0) {
        if (x & 1) {
            if (visit(x) != 0) goto loc_1;
            field = (*(unsigned long long *)(base + 8));
        }
        return field;
    }
loc_1:
    return 77;
}
";
const LOOP: &str = "unsigned sample(unsigned x) {
    while (1) {
        if (x == 0) break;
        if (visit(x)) return x;
        x -= 1;
    }
    return 0;
}
";
const BOUND: &str = "unsigned sample(unsigned x) {
    unsigned int y;
    y = ((((signed int)(x)) >= 3) ? x : 2);
    return y;
}
";
#[test]
fn refuse_other_entries_aliasing_and_shadowing() {
    for bad in [
        FALLBACK.replace(
            "    unsigned int y;",
            "    unsigned int y;\n    if (x == 3) goto loc_1;",
        ),
        REFRESH.replace("    if (x != 0)", "    visit(x);\n    if (x != 0)"),
        REFRESH.replace("    if (x != 0)", "    base = x;\n    if (x != 0)"),
        REFRESH.replace(
            "    if (x != 0)",
            "    (*(unsigned long long *)(base + 8)) = 1;\n    if (x != 0)",
        ),
        REFRESH.replace(
            "unsigned long long field",
            "volatile unsigned long long field",
        ),
        EXIT.replace("y = visit(x);", "unsigned int y = visit(x);"),
        LAZY.replace("return 42;", "return status;"),
        BOUND.replace(" ? x : 2", " ? visit(x) : 2"),
        LOOP.replace("if (x == 0) break;", "if (x == 0) return 1;")
            .replace("return x;", "break;"),
    ] {
        assert_eq!(recover(&bad), bad);
    }
}

#[test]
fn compare_ordered_calls_and_mutating_paths() {
    let dir = std::env::temp_dir().join(format!("uda-branches-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut source = String::from(
        "static unsigned long long words[2]; static unsigned logbook; static int visit(unsigned x) { logbook=logbook*37+x; words[1]+=x; return x%5; }\n",
    );
    let mut checks = String::new();
    for (i, case) in [LAZY, EXIT, FALLBACK, REFRESH, LOOP, BOUND]
        .iter()
        .enumerate()
    {
        let result = recover(case);
        assert_ne!(&result, case, "{case}");
        assert!(!result.contains("goto "));
        source.push_str(&case.replace("sample", &format!("before{i}")));
        source.push_str(&result.replace("sample", &format!("after{i}")));
        checks.push_str(&format!("{{ logbook=0; words[1]=19; unsigned a=before{i}(x), trace=logbook; unsigned long long mem=words[1]; logbook=0; words[1]=19; unsigned b=after{i}(x); if(a!=b || trace!=logbook || mem!=words[1]) return {}; }}\n",i+1));
    }
    source.push_str(&format!(
        "int main(void){{for(unsigned x=0;x<65536;++x){{{checks}}}}}"
    ));
    fs::write(dir.join("paths.c"), source).unwrap();
    for opt in ["-O0", "-O2"] {
        assert!(
            Command::new("clang")
                .current_dir(&dir)
                .args([
                    "-std=gnu11",
                    opt,
                    "-fsanitize=undefined",
                    "-fno-sanitize-recover=all",
                    "paths.c",
                    "-o",
                    "check"
                ])
                .status()
                .unwrap()
                .success()
        );
        assert!(Command::new(dir.join("check")).status().unwrap().success());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pointer_walk_retains_distinct_null_checks() {
    let code = "unsigned sample(unsigned x) {
    if (x != 0) {
        x = visit(x);
        if (x != 0) return x + 1;
    }
    return 0;
}
";
    assert_eq!(recover(code), code);
}
