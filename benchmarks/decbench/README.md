# Local DecBench sample-set evaluation

[Latest paired evaluation and all 17 cases](paired-report.md)

UDA uses Rust for decoding and decompilation. The Python scripts here connect
the CLI to the upstream [DecBench](https://github.com/Noelo-Lab/decbench)
Python evaluator. No external decompiler runs as part of UDA.

The sample set contains hostile binaries. Treat them as data. Never execute
them, their recompiled objects or the generated C. Use a disposable local
directory with the [sample-set kit and reference data](https://huggingface.co/datasets/noelo-lab/decbench-dataset).
Only the evaluation step reads DWARF, reference names and source graphs.
Keep the CLI, reference tree and export directory separate.

## Reproduce

Use a fresh working directory per build. Set KIT to the unzipped kit and
UDA_ROOT to the repository root. Copy the dataset's configs/sample-set
manifest.json and function_results.json into the working directory. Preserve
the relative binary_path and source_cfg_path for each manifest entry when
materialising the reference files. Use the kit from the same sample set.

The measured environment used Python 3.12, DecBench commit
991098685262a7577a9547bc5c102c583346bcdb and rust-joern commit
6b85a04213f1bd747dddde4b23f5c984b0601305. Install both Python packages
and build rust-joern in release mode. Supply GNU objdump with PE support
and GCC cross compilers on PATH. This run used Debian 12 x86_64-linux-gnu-gcc
12.2.0, arm-none-eabi-gcc 12.2.1 and i686-w64-mingw32-gcc 12-posix.
The compiler container had no network access and received C snippets on stdin.
Outputs may differ with other tools. The evaluator uses the pinned internal
external-entry API, so check compatibility before upgrading.

```sh
cargo build --locked --release -p uda --manifest-path "$UDA_ROOT/Cargo.toml"
scripts="$UDA_ROOT/benchmarks/decbench"
python "$scripts/run.py" "$KIT" "$UDA_ROOT/target/release/uda" --c
python "$scripts/validate.py"
sh "$scripts/fixtures.sh" "$UDA_ROOT/target/release/uda"
python "$scripts/check_arm.py" "$KIT" "$UDA_ROOT/target/release/uda"
python "$scripts/evaluate.py" "$KIT"
python "$scripts/summary.py" "$KIT"
```

To compare a prior evaluated run, append its working directory to the
summary command. Run `python "$scripts/compare.py" /path/to/previous`
to write `changes.json` with individual score changes. Run
`python "$scripts/paired.py" /path/to/previous` from the new output
directory to compare the two complete local runs with the published IDA
scores, using only common metrics per function. The script verifies dataset
identity and writes the previous IDA-only matches to `paired.json`. The fixture script
requires Clang and ld.lld. It compiles four independent inputs at two
optimization levels on x86-64 and Thumb, then syntax checks each export
with the corresponding Clang target. It also checks the stripped ELF's
linker records and compares a synthetic Thumb assembly fixture against
the expected decoded register effects. The separate sample-set check uses
host Clang in GNU C11 mode. Neither check runs the exported code.

To validate the local archive, copy the kit's package.py
and functions.json into the working directory and run python package.py.
No submission is performed.

## Interpretation

- output.jsonl preserves stdout, stderr, address and exit status for every
  target. Warning counts refer to functions and can overlap.
- With `--c`, UDA produces C directly. The evaluator removes trailing UDA
  diagnostics before packaging. Omit `--c` for the older Python adapter or
  use `--typed` to evaluate typed listings through that adapter.
- The legacy C adapter maps the emitted integer widths and pointers to C types,
  defaults untyped values to the platform word width and represents opaque
  instructions and unknown argument tails as helper calls. These choices
  affect type and byte scores. Local recompilation uses DecBench's fixup
  pass. Success only means a compiler produced an object.
- scores.jsonl records per-function results. The GED input is the published
  source CFG, rebuilt by DecBench. Type matching uses the external text
  fallback without native variable mappings. Byte matching uses the original
  reference binary and compiler flags extracted by DecBench.
- summary.json reports perfect matches, available counts, paired comparisons
  and the union of functions perfect on any metric. Missing values never
  count as successes. Published tools have different coverage. Compare on
  shared rows for each metric. No metric establishes semantic equivalence.

- The paired union considers only the metrics scored for both producers on
  each function. The overall union uses every available score for each
  producer, so the two comparisons can differ.

## 14 December 2026 adapter baseline

[Machine-readable results](sample-set.json) include the published IDA 9.2,
Binary Ninja and angr values. This was a local run with the upstream scoring
functions. The zip passed kit validation. No results were submitted.

| Measure | Previous UDA | Current UDA |
|---|---:|---:|
| Pseudocode produced | 158/250 | 250/250 |
| Without warnings | 7 | 65 |
| Compiled after fixup | 140 | 243 |
| Perfect on at least one metric | 21 | 65 |

The two counts of 65 measure different things. The previous build could
only analyse the 158 x86-64 targets. Its perfect union on these remained
21 in the current build. All 44 additional perfect unions came from the new
architectures. On paired x86-64 rows, mean graph edit distance fell from
59.45 to 44.85, with 44 improvements and 24 regressions. Mean byte similarity
rose from 0.0864 to 0.1103, with 110 improvements and 21 regressions.
Type matching changed little. The graph match gained for bin_062 was
offset by the one lost for bin_161.

| Metric, only rows scored for both | Rows | UDA perfect | IDA perfect |
|---|---:|---:|---:|
| Graph edit distance | 239 | 56 | 68 |
| Type match | 228 | 9 | 15 |
| Byte match | 154 | 0 | 4 |

The two producers have different variable correspondence data. The public
IDA scores are a reference from the dataset. No fresh IDA run was performed.
These counts do not measure percent parity or prove the pseudocode is correct.

## 14 December 2026 native C run

[Detailed scores](native-sample-set.json) use the same 250 public functions.
The CLI only saw the binary and address. The local evaluation used the kit's
published IDA results. There was no new IDA run or leaderboard submission.
The public set informed development, so these scores are in-sample.

| Measure | Earlier UDA | Native UDA | Published IDA |
|---|---:|---:|---:|
| Perfect on at least one metric | 65/250 | 76/250 | 77/250 |
| Perfect graph | 58/246 | 68/246 | 68/239 |
| Perfect types | 11/234 | 13/234 | 15/230 |
| Perfect bytes | 0/250 | 2/250 | 4/154 |

On shared rows the graph counts were 66 vs 68 of 239, types 11 vs 15 of
228, and bytes 0 vs 4 of 154. Among 243 functions with at least one metric
in common, both tools scored perfectly on some shared metric for 60
functions. UDA alone did so on 13 and IDA alone on 17. The shared union is
therefore 73 vs 77. Each tool can earn its match on a different metric.

Mean graph edit distance rose from 36.25 to 36.42 despite ten new exact
matches. On this measure 44 improved and 51 regressed. Type similarity
rose from 0.097 to 0.181, with 78 improvements and four regressions,
including one lost perfect match. Byte similarity rose from 0.089 to
0.164, with 206 improvements and 15 regressions.

All 250 raw functions passed host Clang syntax checking. The kit compiled
250 after fixups, up from 243. Only 65 functions had no UDA warnings, the
same as before. Repeated CLI extraction produced identical output records.
All 16 synthetic fixture exports passed target-specific syntax checks.
These fixtures were also used for debugging. ARM cross-checks covered
84 functions, 3,451 instruction lengths and 556 direct transfer targets.

The C exporter parses expressions from the existing structured listing.
That run used scalar constructs. The [later FP and SIMD evaluation](../fourth/README.md) covers vector support. The top-level statement rewrites still
depend on the listing format. Machine-state declarations, placeholder calls
and unknown prototypes may compile while omitting important semantics.
