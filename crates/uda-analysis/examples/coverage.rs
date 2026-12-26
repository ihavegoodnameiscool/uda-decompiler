//! Count recovered functions, control-flow gaps and instruction coverage on a local corpus.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).ok_or("pass a binary path")?;
    let decompile = std::env::args_os()
        .nth(2)
        .is_some_and(|arg| arg == "--decompile");
    let bytes = std::fs::read(path)?;
    let image = uda_core::Image::parse(&bytes)?;
    let s = uda_analysis::Session::new(&image)?;
    println!(
        "{}",
        uda_analysis::diagnostics::Report::scan(&s, decompile).summary()
    );
    Ok(())
}
