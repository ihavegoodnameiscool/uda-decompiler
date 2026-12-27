# UDA

UDA is a Rust desktop app and command-line tool for reading compiled programs. Find a string, follow its references into a function, then switch between instructions and pseudocode. UDA reads the file without running or modifying it.

[First walkthrough](docs/start.md) · [Desktop and CLI reference](docs/reference.md) · [Benchmark findings](benchmarks/README.md) · [Decompiler internals](docs/decompiler.md) · [Roadmap](PLAN.md)

## Run UDA

Install [stable Rust and Cargo](https://rustup.rs/) and Git. On macOS, install the Command Line Tools with `xcode-select --install` if you don't have a linker. From a terminal, run

```sh
git clone https://github.com/ihavegoodnameiscool/uda-decompiler.git
cd uda-decompiler
cargo run --release --locked -p uda-desktop
```

The first build downloads and compiles dependencies. **If the app opens with hundreds of functions, it's working.** With no file selected, UDA opens its own executable. You can use it offline after building. No API key or IDA installation is required.

![UDA showing a function list and recovered pseudocode](docs/desktop-pseudocode.png)

## Find your first function

1. Choose **Open** with **Cmd/Ctrl + O** or drop a trusted binary into the window. Parsing runs in the app process.
2. Pick a function in **Functions** and press **F5**. Use **Tab** to compare the pseudocode with the instructions.
3. Looking for a particular message? Press **Shift + F12**, search for its text, select a result and press **X**. Choose a reference and press **F5** to see the function that uses it.

**Alt + Left** goes back. **Cmd/Ctrl + Shift + P** opens the command palette. On a Mac keyboard you may need **Fn** for the function keys.

[Walk through a small program with known source](docs/start.md) to see what UDA should recover, how to check it and what to do if a name or reference is missing.

## Prefer a terminal?

This example builds the CLI and asks it to disassemble the first eight instructions at its own entry point.

```sh
cargo build --release --locked -p uda
target/release/uda target/release/uda disasm --count 8
```

On Windows, use `target\release\uda.exe` for both paths. See the [CLI reference](docs/reference.md#cli) for JSON output, [call tracing](docs/reference.md#decompile-and-follow-calls) and [C export](docs/reference.md#native-scalar-c-export).

## What to expect

- **Files** · ELF, PE and thin Mach-O. Start with x86-64 or little-endian ARM64. The 32-bit lifters are experimental. [Coverage and limits](docs/reference.md#library)
- **Recovery** · Names, types and indirect calls can be incomplete. Check uncertain expressions against the instructions. A missing reference during indexing may appear later. [Quality reports](docs/quality.md)
- **Optional assistant** · Open **Cmd/Ctrl + Shift + A**. Use `/find` for local lookups. Sending a regular question shares context and tool results with OpenCode Go and can incur charges. [Setup](docs/reference.md#opencode-go-assistant) · [Permissions and retention](docs/reference.md#project-and-permissions)

## How does UDA compare with IDA?

On the [718-case first run](benchmarks/eighth/README.md) for libschrift and utf8proc, UDA matched 270 source control-flow graphs and IDA matched 294. On 9,232 previously studied cases, UDA matched 2,953 and IDA matched 2,893. A graph match alone says little about the accuracy of the expressions inside it.

[Read the findings](benchmarks/README.md) for the paired results, DecBench scores, correctness tests, latency measurements and instructions for checking the counts.

## Working on UDA

| Start here | What lives there |
| --- | --- |
| [uda-core](crates/uda-core) | File parsing, symbols and instruction decoding |
| [uda-analysis](crates/uda-analysis) | Control flow, static single assignment (SSA), type recovery and pseudocode |
| [uda-desktop](crates/uda-desktop) | Native interface, navigation, local notebook and assistant |
| [uda-cli](crates/uda-cli) | The `uda` command and JSON output |

[Library example](docs/reference.md#library) · [Development checks](docs/reference.md#checks) · [Desktop design](docs/desktop-design.md)
