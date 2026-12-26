#![cfg(all(
    any(target_arch = "aarch64", target_arch = "x86_64"),
    any(target_os = "macos", target_os = "linux")
))]
#[path = "../benchmarks/quality.rs"]
mod quality;
#[test]
fn recovered_values_match_the_source_corpus() {
    quality::check(&quality::suite(&quality::host(), None, None));
}
