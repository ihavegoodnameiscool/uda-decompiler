//! Time individual desktop backend requests in one loaded session.
use std::{
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    time::Instant,
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args().skip(1);
    let bytes = fs::read(args.next().expect("binary"))?;
    let n: usize = args.next().expect("samples per region").parse()?;
    let start = Instant::now();
    let image = uda_core::Image::parse(&bytes)?;
    let s = uda_analysis::Session::new(&image)?;
    let entries: Vec<_> = s
        .functions()
        .filter(|f| !s.is_import(f.address))
        .map(|f| f.address)
        .collect();
    eprintln!("{} functions in {:?}", entries.len(), start.elapsed());
    println!("region,index,address,micros,lines,digest");
    for k in 0..n {
        for j in 0..3 {
            let r = (j + k) % 3;
            let idx = entries.len() * (r * 2 * n + n / 2 + k) / (6 * n);
            let a = entries[idx];
            let t = Instant::now();
            let result = s.decompile(a);
            let us = t.elapsed().as_micros();
            let report = result?;
            let mut h = DefaultHasher::new();
            report.pseudocode.hash(&mut h);
            report.graph.warnings.hash(&mut h);
            println!(
                "{r},{idx},{a:x},{us},{},{:016x}",
                report.pseudocode.lines().count(),
                h.finish()
            );
        }
    }
    Ok(())
}
