//! Execute only integer listings from the fixed local corpus. Never pass
//! an external image or comparator listing to the compiler.
use super::*;
use std::fmt::Write;

pub(super) const CASES: [&str; 24] = [
    // Compile the actual callees before the wrappers that consume them.
    "affine",
    "pass_pair",
    "swap_pair",
    "chain_pair",
    "select_pair",
    "saved_pair",
    "joined_pair",
    "route_pair",
    "cross_pair",
    "threshold",
    "branch_pair",
    "relay_pair",
    "nested_fold",
    "split_return",
    "conditional_sum",
    "recurrence",
    "bounded_sum",
    "odd_steps",
    "shared_left",
    "shared_right",
    "shared_join",
    "shared_fan",
    "shared_loop",
    "shared_root",
];

pub(super) fn verify(score: &Score) -> usize {
    let tmp = tempfile::tempdir().unwrap();
    let mut src = String::from(
        r#"#include <tuple>
#include <cstdint>
#include <cstdio>
using u8=uint8_t; using u16=uint16_t; using u32=uint32_t; using u64=uint64_t;
using bits8=u8; using bits16=u16; using bits32=u32; using bits64=u64;
using i32=int32_t; using i64=int64_t;
"#,
    );
    let mut main = String::from("int main(){\n");
    let mut checks = 0;
    for name in CASES {
        let sample = score.samples.iter().find(|s| s.name == name).unwrap();
        let reference = FUNCTIONS.iter().find(|f| f.0 == name).unwrap().1;
        for line in sample.uda.lines() {
            let line = line.trim().replace("corpus::", "");
            if line.starts_with('(')
                && let Some((lhs, rhs)) = line.split_once(" = (")
            {
                writeln!(src, "std::tie{lhs} = std::make_tuple({rhs}").unwrap();
            } else {
                writeln!(src, "{line}").unwrap();
            }
        }
        main.push_str("{ static const u32 tests[][3]={\n");
        for (x, y) in pairs() {
            writeln!(main, "{{{x}u,{y}u,{}u}},", reference(x, y)).unwrap();
            checks += 1;
        }
        writeln!(main,"}}; for(auto &t:tests) if(u32({name}(t[0],t[1]))!=t[2]) {{ fprintf(stderr,\"{name}(%u,%u) failed at O{}\\n\",t[0],t[1]);return 1; }} }}",score.opt).unwrap();
    }
    let path = tmp.path().join("listing.cpp");
    let bin = tmp.path().join("check");
    fs::write(&path, format!("{src}{main}return 0;}}")).unwrap();
    command(
        Command::new("clang++")
            .args(["-std=c++17", "-O0", "-Werror=return-type", "-fwrapv"])
            .arg(path)
            .arg("-o")
            .arg(&bin),
    );
    command(&mut Command::new(bin));
    checks
}
