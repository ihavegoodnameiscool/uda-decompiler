use clap::{Parser, Subcommand};
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};
use uda_core::Image;

#[derive(Parser)]
#[command(version, about = "Inspect a local binary without running it")]
struct Args {
    /// A linked ELF, PE or thin Mach-O image
    file: PathBuf,
    /// Emit machine-readable output
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Option<Command>,
}
#[derive(Subcommand)]
enum Command {
    /// List recovered C++ classes, base offsets and virtual tables
    Classes,
    /// Report coverage of function candidates, grouped by reason
    Diagnostics {
        /// Include rendering, call and flag diagnostics (slower)
        #[arg(long)]
        decompile: bool,
    },
    /// Recover pseudocode by function name or address (defaults to entry)
    Decompile {
        /// Annotate register parameters using recovered types
        #[arg(long, conflicts_with = "json")]
        typed: bool,
        /// Export the recovered scalar function in C syntax
        #[arg(long,conflicts_with_all=["typed","ssa","blocks","json"])]
        c: bool,
        function: Option<String>,
        #[arg(long)]
        blocks: bool,
        /// Show versioned definitions, types and merge inputs
        #[arg(long)]
        ssa: bool,
    },
    /// Follow static calls from a function or search for callers
    Trace {
        function: Option<String>,
        #[arg(long, default_value_t = 3)]
        depth: usize,
        #[arg(long, default_value_t = 64)]
        limit: usize,
        #[arg(long)]
        callers: bool,
        /// Keep all call sites on shortest paths to this name or address
        #[arg(long)]
        to: Option<String>,
        /// Include pseudocode for each distinct function in the trace
        #[arg(long, conflicts_with = "dot")]
        code: bool,
        /// Include pseudocode and the last writes reaching each inferred call argument
        #[arg(long, conflicts_with = "dot")]
        arguments: bool,
        #[arg(long, conflicts_with = "json")]
        dot: bool,
    },
    /// List named function candidates and the entry point
    Functions { filter: Option<String> },

    /// List named definitions, optionally matching a substring
    Symbols { filter: Option<String> },
    /// Read instructions starting at the entry point or a virtual address
    Disasm {
        #[arg(long,value_parser=parse_address)]
        address: Option<u64>,
        #[arg(short, long, default_value_t = 16)]
        count: usize,
    },
}
fn parse_address(s: &str) -> Result<u64, std::num::ParseIntError> {
    match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => s.parse(),
    }
}
fn call_kind(site: &uda_analysis::Site) -> &'static str {
    match (site.inferred, site.tail) {
        (true, true) => "inferred tail ",
        (true, false) => "inferred ",
        (false, true) => "tail ",
        _ => "",
    }
}
fn print_arguments(out: &mut impl Write, calls: &[uda_analysis::CallInputs]) -> io::Result<()> {
    use uda_analysis::Source::*;
    for call in calls {
        write!(out, "// call {:#x}", call.address)?;
        if let Some(proto) = &call.prototype {
            write!(out, "   {}   {} (", proto.library, proto.result)?;
            for (k, ty) in proto.parameters.iter().enumerate() {
                if k != 0 {
                    write!(out, ", ")?;
                }
                write!(out, "{ty}")?;
            }
            if proto.variadic {
                write!(out, ", ...")?;
            }
            write!(out, ")")?;
        }
        if let Some(off) = call.table_offset {
            write!(out, "   dispatch slot {} (+{off:#x})", off / 8)?;
        } else if let Some(load) = &call.callback_load {
            write!(
                out,
                "   callback pointer at offset {:#x}, loaded at",
                load.offset
            )?;
            for pc in &load.instructions {
                write!(out, " {pc:#x}")?;
            }
        }
        if !call.candidates.is_empty() {
            write!(out, "   possible targets")?;
            for address in &call.candidates {
                write!(out, " {address:#x}")?;
            }
        }
        if let Some(reason) = call.site_evidence {
            write!(out, "   site only ({reason})")?;
            if !call.excluded.is_empty() {
                write!(out, "   excluded {}", call.excluded.join(", "))?;
            }
        }
        if let Some(reason) = call.partial_reason {
            write!(out, "   partial evidence ({reason})")?;
        }
        if call.convention.buffer() {
            write!(out, "   output buffer in x8")?;
        } else if let uda_analysis::ReturnConvention::Pair { second_bits } = call.convention {
            write!(
                out,
                "   two-register result ({second_bits}-bit second word)"
            )?;
        }
        if let Some(view) = call.result_view {
            write!(out, "   result used as {view}")?;
        }
        for a in &call.possible {
            let evidence = if call.corroborated.contains(&a.register) {
                "repeated setup"
            } else if call.callback_setup.contains(&a.register) {
                "callback setup"
            } else {
                "possible"
            };
            write!(out, "   {evidence} {}", a.register)?;
            if let Some(s) = &a.literal {
                write!(out, " ({:#x} {})", s.address, s.quoted())?;
            } else if let Some(value) = a.value {
                write!(out, " ({value:#x})")?;
            }
        }
        for a in &call.stack_arguments {
            write!(
                out,
                "   [sp+{}] {} from {:#x}",
                a.offset, a.inferred_type, a.store
            )?;
        }
        let Some(args) = &call.arguments else {
            writeln!(out, "   unknown arguments")?;
            continue;
        };
        if args.is_empty() {
            write!(out, "   no integer inputs inferred")?;
        }
        for a in args {
            let values = a
                .sources
                .iter()
                .map(|s| match s {
                    Entry => "function input".to_string(),
                    Write(pc) => format!("write at {pc:#x}"),
                    CallResult(pc) => format!("result of {pc:#x}"),
                    Clobbered(pc) => format!("clobbered at {pc:#x}"),
                    Unknown(pc) => format!("unknown after {pc:#x}"),
                    Truncated => "search limit".into(),
                })
                .collect::<Vec<_>>()
                .join(" or ");
            write!(out, "   {} ← {values}", a.register)?;
            if let Some(w) = a.read_width {
                write!(out, " ({w}-bit read)")?;
            }
            if let Some(w) = a.caller_width {
                write!(out, " ({w}-bit setup across callers)")?;
            }
            if let Some(s) = &a.literal {
                write!(out, " ({:#x} {})", s.address, s.quoted())?;
            }
        }
        writeln!(out)?;
    }
    Ok(())
}
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let bytes = fs::read(&args.file).map_err(|e| format!("{}: {e}", args.file.display()))?;
    let image = Image::parse(&bytes)?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    match args.command {
        Some(Command::Classes) => {
            let session = uda_analysis::Session::new(&image)?;
            if args.json {
                serde_json::to_writer(&mut out, session.classes())?;
            } else {
                for c in session.classes().values() {
                    writeln!(out, "{:#x} class {}", c.descriptor, c.name)?;
                    for b in &c.bases {
                        let access = if b.public { "public" } else { "non-public" };
                        let at = if let Some(slot) = b.virtual_slot {
                            format!("virtual slot {slot}")
                        } else {
                            format!("offset +{}", b.offset.unwrap_or_default())
                        };
                        writeln!(out, "    {access} {} ({at})", b.name)?;
                    }
                    if let Some(layout) = &c.subobjects {
                        for part in layout {
                            writeln!(
                                out,
                                "    +{} {}{}",
                                part.offset,
                                if part.virtual_base { "virtual " } else { "" },
                                part.name
                            )?;
                        }
                    }
                    for t in &c.tables {
                        writeln!(
                            out,
                            "    vtable {:#x} at +{}",
                            t.address, t.subobject_offset
                        )?;
                        for (slot, &method) in t.methods.iter().enumerate() {
                            writeln!(
                                out,
                                "        [{slot}] {method:#x} {}",
                                session.function(method).name
                            )?;
                        }
                    }
                }
            }
        }
        Some(Command::Diagnostics { decompile }) => {
            let session = uda_analysis::Session::new(&image)?;
            let report = uda_analysis::diagnostics::Report::scan(&session, decompile);
            if args.json {
                serde_json::to_writer_pretty(&mut out, &report)?;
            } else {
                writeln!(out, "{}", report.summary())?;
            }
        }
        None => {
            let info = image.info();
            if args.json {
                serde_json::to_writer(&mut out, info)?;
            } else {
                writeln!(
                    out,
                    "{}  {}  {} bytes",
                    info.format, info.architecture, info.size
                )?;
                writeln!(out, "SHA-256  {}", info.sha256)?;
                writeln!(
                    out,
                    "Entry    {}",
                    info.entry
                        .map_or_else(|| "unknown".into(), |a| format!("{a:#x}"))
                )?;
                writeln!(
                    out,
                    "{:<18} {:>12} {:>12}  Section",
                    "Virtual address", "Size", "File offset"
                )?;
                for s in &info.sections {
                    writeln!(
                        out,
                        "{:#018x} {:>12} {:>12}  {}{}",
                        s.address,
                        s.size,
                        s.file_offset
                            .map_or_else(|| "-".into(), |o| format!("{o:#x}")),
                        s.name.escape_default(),
                        if s.code { " [code]" } else { "" }
                    )?;
                }
            }
        }
        Some(Command::Functions { filter }) => {
            let session = uda_analysis::Session::new(&image)?;
            let functions: Vec<_> = session
                .functions()
                .filter(|f| filter.as_ref().is_none_or(|x| f.name.contains(x)))
                .collect();
            if args.json {
                serde_json::to_writer(&mut out, &functions)?;
            } else {
                for f in functions {
                    writeln!(
                        out,
                        "{:#018x}  {}  [{}]",
                        f.address,
                        f.name.escape_debug(),
                        f.source
                    )?;
                }
            }
        }
        Some(Command::Decompile {
            typed,
            c,
            function,
            blocks,
            ssa,
        }) => {
            let session = uda_analysis::Session::new(&image)?;
            let report = session.decompile(session.resolve(function.as_deref())?)?;
            if c {
                write!(out, "{}", report.c_source()?)?;
                return Ok(());
            }
            if args.json {
                serde_json::to_writer(&mut out, &report)?;
            } else {
                writeln!(
                    out,
                    "// {:#x}   {:?}   {}",
                    report.graph.function.address,
                    report.abi,
                    if report.rendering == uda_analysis::Rendering::Declaration {
                        "external declaration"
                    } else {
                        "inferred inputs and result"
                    }
                )?;
                if typed {
                    write!(out, "{}", report.typed_listing())?;
                } else {
                    write!(out, "{}", report.pseudocode)?;
                }
                if ssa {
                    if let Some(program) = report.ssa_listing() {
                        writeln!(out, "\n{program}")?;
                    } else {
                        writeln!(out, "// SSA unavailable for this function")?;
                    }
                }
                if blocks {
                    for block in &report.graph.blocks {
                        writeln!(out, "\nloc_{:x}:", block.address)?;
                        for i in &block.instructions {
                            writeln!(out, "  {:#x}   {}", i.address, i.text)?;
                        }
                        for a in &block.successors {
                            writeln!(out, "  -> {a:#x}")?;
                        }
                    }
                }
                for warning in report.graph.warnings {
                    writeln!(out, "// warning: {warning}")?;
                }
            }
        }
        Some(Command::Trace {
            function,
            depth,
            limit,
            callers,
            dot,
            code,
            arguments,
            to,
        }) => {
            let session = uda_analysis::Session::new(&image)?;
            let root = session.resolve(function.as_deref())?;
            let mut trace = session.trace(root, depth, limit, callers)?;
            if let Some(target) = to {
                trace.restrict_to(session.resolve(Some(&target))?)?;
            }
            if code || arguments {
                session.include_code(&mut trace);
            }
            let name = |addr| session.function(addr).name.escape_debug().to_string();
            if args.json {
                serde_json::to_writer(&mut out, &trace)?;
            } else if dot {
                writeln!(out, "digraph calls {{")?;
                for f in &trace.nodes {
                    writeln!(
                        out,
                        r#"  f{:x} [label="{}\n{:#x}"];"#,
                        f.address,
                        name(f.address),
                        f.address
                    )?;
                }
                for e in &trace.edges {
                    let target = e
                        .target
                        .map_or_else(|| format!("unknown_{:x}", e.address), |a| format!("f{a:x}"));
                    let kind = call_kind(e);
                    writeln!(
                        out,
                        r#"  f{:x} -> {target} [label="{kind}{:#x}"];"#,
                        e.caller, e.address
                    )?;
                }
                writeln!(out, "}}")?;
                for warning in trace.warnings {
                    eprintln!("{warning}");
                }
            } else {
                writeln!(
                    out,
                    "{} {root:#x}   {}   ({} functions examined)",
                    name(root),
                    if callers { "callers" } else { "callees" },
                    trace.indexed
                )?;
                for e in trace.edges {
                    let target = e.target.map_or_else(
                        || format!("? ({})", e.instruction),
                        |a| format!("{} {a:#x}", name(a)),
                    );
                    writeln!(
                        out,
                        "  {} {:#x}  @ {:#x}  {}->  {target}",
                        name(e.caller),
                        e.caller,
                        e.address,
                        call_kind(&e)
                    )?;
                }
                for report in trace.code {
                    writeln!(
                        out,
                        "\n// {:#x}   inferred inputs and result",
                        report.address
                    )?;
                    write!(out, "{}", report.pseudocode)?;
                    if arguments {
                        print_arguments(&mut out, &report.call_inputs)?;
                    }
                    for warning in report.warnings {
                        writeln!(out, "// warning: {warning}")?;
                    }
                }
                for warning in trace.warnings {
                    writeln!(out, "warning: {warning}")?;
                }
            }
        }
        Some(Command::Symbols { filter }) => {
            let mut symbols = image.symbols();
            if let Some(pattern) = filter {
                symbols.retain(|s| s.name.contains(&pattern));
            }
            if args.json {
                serde_json::to_writer(&mut out, &symbols)?;
            } else {
                for s in symbols {
                    writeln!(out, "{:#018x}  {}", s.address, s.name.escape_default())?;
                }
            }
        }
        Some(Command::Disasm { address, count }) => {
            let listing = image.disassemble(address, count)?;
            if args.json {
                serde_json::to_writer(&mut out, &listing)?;
            } else {
                for i in listing.instructions {
                    let raw = i
                        .bytes
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<Vec<_>>()
                        .join(" ");
                    writeln!(out, "{:#018x}  {raw:<24}  {}", i.address, i.text)?;
                }
                writeln!(out, "{:?} at {:#x}", listing.stop, listing.next_address)?;
            }
        }
    }
    if args.json {
        writeln!(out)?;
    }
    out.flush()?;
    Ok(())
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err)
            if err
                .downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe) =>
        {
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("uda: {err}");
            ExitCode::FAILURE
        }
    }
}
