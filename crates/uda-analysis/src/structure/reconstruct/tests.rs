use super::*;
use std::{fmt::Write, fs, process::Command};

#[test]
fn reject_incomplete_regions_and_binding_changes() {
    let diamond = "unsigned int f(unsigned int x) {
    unsigned int answer;
    if (x == 0) {
        answer = 0;
    } else {
        answer = compute(x);
    }
    return answer;
}
";
    assert!(recover(diamond).contains("if (x != 0)"));
    for s in [
        diamond.replace("compute(x)", "compute(answer)"),
        diamond.replace("if (x", "capture(&answer);\n    if (x"),
        diamond.replace("if (x", "if (answer"),
        diamond.replace("answer = 0", "answer = compute(0)"),
        diamond.replace("answer = compute", "int answer = compute"),
        diamond.replace("answer = compute", "goto loc_1;\n        answer = compute"),
        diamond.replace("unsigned int answer", "volatile unsigned int answer"),
    ] {
        assert_eq!(recover(&s), s);
    }
    let s = "void f(unsigned int p) {
    if (p == 0) return stop(p);
    while (1) {
        step();
        if (p == 0) return stop(p);
    }
}
";
    assert!(recover(s).contains("while (p != 0)"));
    for body in [
        "int p = next();",
        "if (p) continue;",
        "if (p) break;",
        "loc_1:",
        "if (p) goto loc_2;",
    ] {
        let bad = s.replace("step();", body);
        assert_eq!(recover(&bad), bad);
    }
    let switch = "unsigned int f(unsigned int x) {
    unsigned int key = x;
    if (key == 2) return 3;
    if (key == 4) return 7;
    return 1;
}
";
    assert!(recover(switch).contains("switch (key)"));
    for bad in [
        switch.replace("== 4", "== 2"),
        switch.replace("key ==", "next() =="),
        switch.replace("unsigned int key", "volatile unsigned int key"),
        switch.replace("return 7;", "key = 1;"),
    ] {
        assert_eq!(recover(&bad), bad);
    }
}

#[test]
fn never_commit_a_live_pointer_before_exit() {
    let s = "unsigned int f(unsigned int x) {
    unsigned int p;
    unsigned int n;
    p = x;
    if (p != 0) {
        while (1) {
            n = next(p);
            if (n == 0) break;
            p = n;
        }
    }
    return 1;
}
";
    assert!(recover(s).contains("while (p != 0)"));
    for bad in [
        s.replace("return 1", "return p"),
        s.replace("p = x;", "p = x;\n    escape(&p);"),
        s.replace("unsigned int n;", "unsigned char n;"),
    ] {
        assert_eq!(recover(&bad), bad);
    }
}

#[test]
fn generated_control_flow_preserves_results_and_call_order() {
    // Compile only these test functions, never a listing from an input binary.
    let cases = [
        (
            "unsigned int",
            "    unsigned int y = x & 7;
    if (y == 2) return mark(3);
    if (y == 6) {
        mark(x);
        return mark(5);
    }
    return mark(7);",
            "switch (y)",
        ),
        (
            "unsigned int",
            "    unsigned int value;
    unsigned int result = mark(x & 3);
    value = result;
    if (result == 0) {
        mark(x);
    }
    return value;",
            "return result;",
        ),
        (
            "unsigned int",
            "    unsigned int y = x & 15;
    if (y == 0) return mark(x);
    do {
        mark(y);
        y -= 1;
        if (y & 2) continue;
        mark(x);
    } while (y != 0);
    return mark(x);",
            "while (y != 0) {",
        ),
        (
            "unsigned int",
            "    while (1) {
        if (x == 0) return mark(9);
        mark(x);
        x >>= 1;
    }",
            "while (x != 0)",
        ),
        (
            "unsigned int",
            "    unsigned long long word;
    unsigned long long shifted;
    unsigned int count;
    count = 0;
    word = x;
    if (word == 0) return count;
    while ((shifted = word >> 1), (count += 1), !(!(word > 1))) {
        word = shifted;
    }
    return count;",
            "word >>= 1;",
        ),
        (
            "unsigned int",
            "    unsigned long long a;
    unsigned long long b;
    if (x == 0) {
        a = x;
        b = (x + 4);
    } else {
        mark(x);
        a = 8;
        b = (x + 12);
    }
    return mark(a + b);",
            "if (x != 0)",
        ),
        (
            "unsigned long long",
            "    unsigned long long p;
    unsigned long long link;
    unsigned long long data = x;
    link = x & 1 ? (unsigned long long)&data : 0;
    p = x & 2 ? (unsigned long long)&link : 0;
    if (p != 0) {
        p = (*(unsigned long long *)p);
        if (p != 0) return (*(unsigned long long *)p);
    }
    return 0;",
            "return p != 0 ?",
        ),
        (
            "unsigned int",
            "    unsigned __int128 v0;
    unsigned __int128 v1;
    unsigned int arm_fpcc = 1 << (x & 3);
    v0 = ((unsigned __int128)x << 96) | x;
    v1 = mark(x + 1);
    v0 = ((arm_fpcc & 13) != 0 ? ((unsigned int)(v0)) : ((unsigned int)(v1)));
    return (unsigned int)(v0 ^ (v0 >> 96));",
            "if ((arm_fpcc & 13) == 0)",
        ),
        (
            "unsigned int",
            "    unsigned int p;
    unsigned int n;
    p = x;
    if (p != 0) {
        while (1) {
            mark(p);
            n = p >> 1;
            if (n == 0) break;
            p = n;
        }
    }
    return mark(x);",
            "while (p != 0)",
        ),
        (
            "unsigned int",
            "    unsigned int a = 0;
    unsigned int *p = &a;
    if (mark(x) == 0) return mark(a);
    (*p) = mark(x + 11);
    return mark(a);",
            "if (!(mark(x) == 0))",
        ),
        (
            "unsigned int",
            "    unsigned long long frame[3];
    unsigned long long val;
    unsigned long long phi;
    unsigned long long data = x;
    unsigned long long *address = &data;
    if ((x & 1) == 0) {
        (*(unsigned long long *)(unsigned long long)((frame + 1))) = 0;
        phi = 0;
    } else {
        val = (*(unsigned long long *)address);
        (*(unsigned long long *)(unsigned long long)((frame + 1))) = val;
        phi = val;
    }
    return mark(frame[1]) + phi;",
            "((frame + 1))) = phi;",
        ),
    ];
    let mut program = String::from(
        "static unsigned trace; static unsigned mark(unsigned x){trace=trace*37+x;return x^3;}\n",
    );
    let mut main = String::from(
        "int main(void){ for(unsigned x=0;x<65536;x++){unsigned trace0; unsigned long long a,b;\n",
    );
    for (i, (ty, body, needle)) in cases.iter().enumerate() {
        let before = format!("{ty} test(unsigned long long x) {{\n{body}\n}}\n");
        let after = recover(&before);
        assert!(after.contains(needle), "{after}");
        program.push_str(&before.replacen(" test(", &format!(" before{i}("), 1));
        program.push_str(&after.replacen(" test(", &format!(" after{i}("), 1));
        writeln!(main,"trace=0;a=before{i}(x); trace0=trace; trace=0; b=after{i}(x); if(a!=b||trace0!=trace) return {};",i+1).unwrap();
    }
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("cf.c");
    let exe = tmp.path().join("cf");
    fs::write(&path, program + &main + "}return 0;}").unwrap();
    for opt in ["-O0", "-O2"] {
        assert!(
            Command::new("cc")
                .args([opt, "-std=gnu11", "-Werror=uninitialized"])
                .arg(&path)
                .arg("-o")
                .arg(&exe)
                .status()
                .unwrap()
                .success()
        );
        let status = Command::new(&exe).status().unwrap();
        assert!(status.success(), "{opt} failed on case {status}");
    }
}

#[test]
fn bounded_copies_preserve_empty_edges_limits_and_store_order() {
    let branched = "u64 test(u64 start, u64 end, u64 cap, u64 out) {
    u64 n;
    if (start == end) {
        n = 0;
    } else {
        u64 tmp = end - start;
        n = ((tmp <= cap) ? tmp : cap);
        memcpy(out, start, n);
        store64(start, start + n);
    }
    store64(out, n);
    return 1;
}
";
    let guarded = "u64 test(u64 start, u64 stop, u64 cap, u64 out) {
    u64 end = stop;
    u64 tmp = end - start;
    u64 n = ((end > start) ? ((tmp < cap) ? tmp : cap) : 0);
    memcpy(out, start, n);
    return n;
}
";
    for reject in [
        branched.replace("tmp <= cap", "tmp >= cap"),
        branched.replace("tmp : cap", "tmp : out"),
        branched.replace("n = 0;", "store64(out, 7);"),
        branched.replace("return 1;", "return n;"),
        branched.replace("start + n", "start + tmp"),
        branched.replace("u64 n;", "u64 n;\n    save(&n);"),
        guarded.replace("end > start", "end >= start"),
    ] {
        let mut lines: Vec<_> = reject.lines().map(str::to_owned).collect();
        bounds::recover(&mut lines);
        assert_eq!(lines.join("\n"), reject.trim_end());
    }
    let mut program = String::from(
        r#"
typedef unsigned long long u64;
static u64 trace[16], size;
static void store64(u64 addr,u64 v){trace[size++]=1;trace[size++]=addr;trace[size++]=v;}
static void copy_bytes(u64 dst,u64 src,u64 n){trace[size++]=2;trace[size++]=dst;trace[size++]=src;trace[size++]=n;}
"#,
    );
    let mut main = String::from(
        r#"
int main(void) {
    u64 values[]={0,1,2,4,15,16,17,1ull<<63,~0ull};
    for(unsigned a=0;a<9;a++) for(unsigned b=0;b<9;b++) for(unsigned c=0;c<9;c++){
        u64 start=values[a],end=values[b],cap=values[c],saved[16],count,result;
"#,
    );
    for (i, before) in [branched, guarded].into_iter().enumerate() {
        let after = pseudocode(before.to_owned());
        assert!(
            after.contains("if (n > cap)") && !after.contains("tmp"),
            "{after}"
        );
        for (prefix, s) in [("before", before), ("after", after.as_str())] {
            program.push_str(
                &s.replace("test(", &format!("{prefix}{i}("))
                    .replace("memcpy(", "copy_bytes("),
            );
            program.push('\n');
        }
        writeln!(
            main,
            r#"
        size=0; result=before{i}(start,end,cap,27); count=size;
        for(unsigned j=0;j<count;j++) saved[j]=trace[j];
        size=0;
        if(after{i}(start,end,cap,27)!=result || count!=size) return 1;
        for(unsigned j=0;j<count;j++) if(saved[j]!=trace[j]) return 2;"#
        )
        .unwrap();
    }
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("bounds.c");
    let exe = tmp.path().join("bounds");
    fs::write(&path, program + &main + "} return 0;}").unwrap();
    for opt in ["-O0", "-O2"] {
        assert!(
            Command::new("cc")
                .arg(opt)
                .arg(&path)
                .arg("-o")
                .arg(&exe)
                .status()
                .unwrap()
                .success()
        );
        assert!(Command::new(&exe).status().unwrap().success());
    }
}

#[test]
fn interval_rejects_ambiguous_exits_and_captured_names() {
    for body in [
        "    do {\n        while (x) {\n            if (y) break;\n        }\n    } while (0);",
        "    do {\n        switch (x) {\n            case 1: break;\n        }\n    } while (0);",
        "    do {\n        if (x) break;\n        x++;\n    } while (y);",
        "    do {\n        unsigned int x = y;\n        if (x) {\n            if (y) break;\n        }\n        mark(x);\n    } while (0);",
    ] {
        let code = format!(
            "unsigned int f(unsigned int x, unsigned int y) {{\n{body}\n    return x;\n}}\n"
        );
        assert_eq!(intervals(code.clone()), code);
    }
    let shared = "    if (a) {
        if (b) {
            if (c) goto loc_fail;
        }
        break;
    }
    loc_fail:
    if (d) goto loc_fail;";
    let mut v = shared.lines().map(str::to_owned).collect::<Vec<_>>();
    v.insert(0, "do {".into());
    let orig = v.clone();
    interval::recover(&mut v);
    assert_eq!(v, orig);
}

#[test]
fn interval_paths_preserve_laziness_scopes_and_cleanup() {
    let cases = [
        (
            "    do {
        if (mark(x) & 1) break;
        if (mark(x >> 1) & 1) continue;
        r = mark(x + 1);
    } while (0);
    return mark(r);",
            " && ",
        ),
        (
            "    do {
        if (mark(x) & 1) {
            r = mark(x + 2);
            break;
        }
        r = mark(x + 3);
    } while (0);
    return mark(r);",
            "} else {",
        ),
        (
            "    do {
        if (mark(x) & 1) {
            r = mark(x >> 1);
            if (r & 1) {
                r = mark(x >> 2);
                if (r & 1) goto loc_failure;
            }
            r = mark(6);
            break;
        }
        loc_failure:
        r = mark(7);
    } while (0);
    r += 11;
    return r;",
            " || ",
        ),
        (
            "    do {
        if (mark(x) & 1) break;
        if (mark(x >> 1) & 1) {
            r = mark(13);
            goto loc_join;
        }
        r = mark(18);
        loc_join:
        if (r & 1) {
            r = mark(r);
        } else {
            r = mark(x);
        }
    } while (0);
    r += 5;
    return r;",
            "    if (mark(x) & 1) {",
        ),
        (
            "    if (mark(x) & 1) {
        r = mark(x + 1);
        if (mark(r) & 2) {
            r = mark(r + 1);
            r = mark(r + 2);
        } else {
            r = mark(r + 3);
        }
    } else {
        r = mark(x + 5);
    }
    r += 11;
    return r;",
            "if (!(mark(x) & 1))",
        ),
        (
            "    if (r != 0) {
        r = mark(x);
        r += 3;
        r ^= 5;
        if (r & 1) {
            r = mark(r);
        } else {
            r = mark(x);
        }
        r += 2;
        r = mark(r);
    }
    r += 3;
    return r;",
            "if (r == 0)",
        ),
    ];
    let mut src = String::from(
        "static unsigned trace[64],n;static unsigned mark(unsigned x){trace[n++]=x;return x^13;}\n",
    );
    let mut main = String::from(
        "int main(void){unsigned a,b,count,saved[64];for(unsigned i=0;i<65536;i++){\n",
    );
    for (i, (body, needle)) in cases.iter().enumerate() {
        let before =
            format!("unsigned int test(unsigned int x) {{\n    unsigned int r = x;\n{body}\n}}\n");
        let after = intervals(before.clone());
        assert!(
            after.contains(needle) && !after.contains("while (0)"),
            "{after}"
        );
        src.push_str(&before.replacen("test(", &format!("before{i}("), 1));
        src.push_str(&after.replacen("test(", &format!("after{i}("), 1));
        writeln!(main,"n=0;a=before{i}(i);count=n;for(unsigned j=0;j<n;j++)saved[j]=trace[j];n=0;b=after{i}(i);if(a!=b||count!=n)return 1;for(unsigned j=0;j<n;j++)if(saved[j]!=trace[j])return 2;").unwrap();
    }
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("interval.c");
    let exe = tmp.path().join("interval");
    fs::write(&path, src + &main + "}return 0;}").unwrap();
    for opt in ["-O0", "-O2"] {
        assert!(
            Command::new("cc")
                .args([opt, "-Werror=uninitialized"])
                .arg(&path)
                .arg("-o")
                .arg(&exe)
                .status()
                .unwrap()
                .success()
        );
        assert!(Command::new(&exe).status().unwrap().success());
    }
}

#[test]
fn restore_bindings_do_not_escape_a_shared_exit() {
    let before = "unsigned int test(unsigned int x) {
    unsigned int r;
    do {
        if (x) goto loc_other;
        r = 1;
        break;
        loc_other:
        r = 2;
    } while (0);
    unsigned long long loaded2 = r;
    return loaded2;
}
";
    let after = intervals(before.to_owned());
    assert_eq!(
        after.matches("unsigned long long loaded2").count(),
        2,
        "{after}"
    );
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("restore.c");
    fs::write(&file, &after).unwrap();
    assert!(
        Command::new("cc")
            .arg("-fsyntax-only")
            .arg(file)
            .status()
            .unwrap()
            .success(),
        "{after}"
    );
    let native = before.replace("while (0)", "while (false)");
    assert_eq!(pseudocode(native.clone()), native);
}
