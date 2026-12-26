# UDA

**Read-only static analysis and decompilation for local binaries.**

UDA is a Rust workspace for inspecting ELF, PE, and thin Mach-O programs without running or modifying them. It includes a native desktop app, a command-line interface, and reusable analysis libraries.

[Detailed reference](docs/reference.md) · [Decompiler design](docs/decompiler.md) · [Quality reports](docs/quality.md) · [Roadmap](PLAN.md)

> **Reality check:** Static recovery can be incomplete. Indirect calls, types, and signatures may be wrong, so treat the output as evidence to review—not as guaranteed equivalent source. Only open trusted files; parsing happens in process.

![UDA pseudocode view](docs/desktop-pseudocode.png)

## Features

- Interactive disassembly and pseudocode with function navigation.
- String search, cross-references, bookmarks, tabs, and hex view.
- Call tracing, diagnostics, SSA inspection, typed listings, and scalar C export.
- An optional OpenCode Go assistant for explanations and investigations.
- Reproducible benchmark suites and side-by-side quality reports.

## Project layout

| Path | Component |
| --- | --- |
| `crates/uda-desktop` | Native desktop application |
| `crates/uda-cli` | The `uda` command-line tool |
| `crates/uda-analysis` | Decompiler, SSA, call tracing, and diagnostics |
| `crates/uda-core` | Binary parsing and instruction decoding |

## Quick start

Install a recent stable Rust toolchain, then run commands from the repository root.

### Desktop app

```sh
cargo run --release --locked -p uda-desktop
cargo run --release --locked -p uda-desktop -- /path/to/program
```

Without a path, UDA inspects its own executable. You can also use the folder button or drop a trusted program onto the window. The input remains read-only.

### Command line

```sh
cargo build --locked --release -p uda

target/release/uda /path/to/program functions
target/release/uda /path/to/program disasm --count 16
target/release/uda /path/to/program decompile main --typed
target/release/uda /path/to/program trace main --depth 3
```

On Windows, use `target/release/uda.exe`. Function selectors accept names, unique final name components, or virtual addresses. Global `--json` enables machine-readable output for supported commands.

See the [CLI and decompilation guide](docs/reference.md#cli) for all commands and options.

## Desktop essentials

| Action | Control |
| --- | --- |
| Open a binary | `Cmd/Ctrl + O` |
| Open the command palette | `Cmd/Ctrl + Shift + P` |
| Open Strings | `Shift + F12` |
| Show references | `X` |
| Toggle assembly and pseudocode | `Tab` or `F5` |
| Go to a virtual address | `Cmd/Ctrl + G` |
| Open the assistant | `Cmd/Ctrl + Shift + A` |
| Navigate backward or forward | `Alt + Left` or `Alt + Right` |

The Functions list fills in as a background worker analyzes the binary. Use the file map, function links, and cross-reference chooser to move around; the Output pane explains incomplete analysis.

Read the [desktop guide](docs/reference.md#desktop) and [workspace and shortcut reference](docs/reference.md#desktop-workspace) for the full interface.

## Optional AI assistant

Press `Cmd/Ctrl + Shift + A` and configure an [OpenCode Go](https://opencode.ai/docs/console/go/) API key in Settings. UDA keeps the key in memory for the session.

> **Privacy:** Assistant requests send your question and bounded program context to OpenCode Go. Review excerpts and tool permissions, and only use files you can share. The assistant cannot execute shell commands or modify the input binary.

See the [assistant guide](docs/reference.md#opencode-go-assistant) for investigations, function improvements, local search, attachments, and permission controls.

## Decompiler example

Try the included Rust example:

```sh
cargo build --locked --release -p uda
rustc --edition 2024 -C opt-level=2 crates/uda-analysis/examples/ledger.rs -o target/ledger

target/release/uda target/ledger functions ledger
target/release/uda target/ledger trace total --to adjust --arguments
target/release/uda target/ledger decompile invoice --blocks
target/release/uda target/ledger decompile total --ssa
target/release/uda target/ledger decompile total --c
target/release/uda target/ledger diagnostics --decompile
```

These commands inspect possible static paths; they do not execute the input. Architecture coverage and known limits are documented in the [decompiler design notes](docs/decompiler.md) and [detailed CLI guide](docs/reference.md#decompile-and-follow-calls).

## Benchmarks and evidence

Benchmark code, frozen results, and reproduction steps live in [`benchmarks/`](benchmarks/).

| Resource | What it covers |
| --- | --- |
| [DecBench evaluation](benchmarks/decbench/README.md) | Native C export, upstream DecBench scoring, reproduction steps, and limitations |
| [Independent local comparison](benchmarks/blind/README.md) | A frozen holdout comparison with local Hex-Rays, including hashes and procedure |
| [Quality reports](docs/quality.md) | Side-by-side pseudocode, control flow, signatures, objects, and regression checks |
| [Control-flow suite](benchmarks/cf/README.md) | Control-flow comparisons and coverage measurements |
| [SSA suite](benchmarks/ssa/README.md) | SSA-focused analysis and checks |
| [All benchmark suites](benchmarks/) | Additional IR, latency, loop, holdout, and historical runs |

These reports measure specific samples and metrics. They do not establish semantic equivalence or guarantee performance on other binaries.

## Library API

```rust
let bytes = std::fs::read(path)?;
let image = uda_core::Image::parse(&bytes)?;
let listing = image.disassemble(image.info().entry, 16)?;
let session = uda_analysis::Session::new(&image)?;
let entry = session.resolve(None)?;
let report = session.decompile(entry)?;
let trace = session.trace(entry, 3, 64, false)?;
```

The image borrows the input. Symbol lookup can be empty for stripped programs, and instruction/decompiler coverage varies by architecture. See the [library notes](docs/reference.md#library) for formats, decoding, and safety limits.

## Development checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run --locked -p uda-analysis --example quality
```

For the complete command reference, assistant privacy controls, workspace customization, and native C export notes, see the [detailed reference](docs/reference.md).
