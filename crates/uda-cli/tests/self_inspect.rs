#[cfg(all(
    any(target_arch = "aarch64", target_arch = "x86_64"),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
#[test]
fn entry_listing_matches_summary() {
    let exe = env!("CARGO_BIN_EXE_uda");
    let query = |args: &[&str]| {
        let output = std::process::Command::new(exe)
            .args([exe, "--json"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    let summary = query(&[]);
    let listing = query(&["disasm", "-c", "1"]);
    assert!(summary["entry"].is_number());
    assert_eq!(listing["instructions"][0]["address"], summary["entry"]);
    assert_eq!(listing["instructions"].as_array().unwrap().len(), 1);
}
