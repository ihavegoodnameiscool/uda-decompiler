# Dominating guards, pointer forwarding and wide arithmetic

14 December 2026

[Implementation notes](../../docs/decompiler.md#dominating-guards-and-scalar-values) cover the scope of the SSA optimizations and instruction lifting. This is a local replay of seven existing matrices using frozen IDA exports. All projects have been seen before. The baseline is the [multi-branch build](../multi/README.md) plus its [Parson and TinyExpr evaluation](../sixth/README.md).

## Executable checks

The [guard generator](guards.py) assembles 100 pairs of predicates for each of ARM64 and x86-64. For every pair it compares UDA's recompiled C with direct C predicates on all pairs of 12 boundary values. The second test reverses the operands. Mixed signedness cases deliberately include comparisons where reversing the first condition would be wrong. Both Clang configurations use undefined-behavior sanitization.

| Source | Export optimization | [Baseline errors](guards-baseline.txt) | [Current errors](guards.txt) | Cases |
|---|---|---:|---:|---:|
| ARM64 | O0 | 1,792 | 0 | 14,400 |
| ARM64 | O2 | 1,792 | 0 | 14,400 |
| x86-64 | O0 | 1,792 | 0 | 14,400 |
| x86-64 | O2 | 1,792 | 0 | 14,400 |

The prior exporter could compare signed operands as unsigned after copying parameters into register-sized words. The same underlying inputs are repeated across architectures and compiler configurations. The error rate is specific to these deliberately stressful cases.

The [wide arithmetic checks](wide.txt) use eight x86-64 source functions compiled with O2 and Os. Each export runs at O0 and O2 under UBSan against 65,732 pairs, skipping undefined source operations. Ten additional fault tests use longjmp to observe the generated trap branches, and two tests exercise maximum quotients with nonzero high halves. This checks fault detection without claiming signal fidelity.

## Reproduction

Run on an Apple Silicon Mac with Clang and Rust from the repository root. The first two checks generate and execute only the local fixtures. The last command recomputes graph summaries from the archived CSV rows.

```sh
cargo build --release --locked -p uda
python3 benchmarks/ir7/guards.py target/release/uda
bash benchmarks/ir7/wide/run.sh target/release/uda
python3 benchmarks/ir7/report.py
```

Baseline SHA-256 `1ff541895a031366e6e42119f95ac666c01f5782bb1ec0b5580cf9298e9e9d20`
Current SHA-256 `8550c43f130d6071037090e3cba97546cbe15cb17ee68a5bd55770c503058c3e`

## Paired results

A graph match means zero graph edit distance. This metric can reward a particular spelling of control flow and cannot establish behavioral equivalence. A missing graph gets no hit in the full comparison. The shared rows require graphs from both tools.

| Suite | Cases | Previous UDA | Current UDA | IDA |
|---|---:|---:|---:|---:|
| Expanded | 2,808 | 775 | 771 | 682 |
| Previous | 1,019 | 336 | 337 | 352 |
| Second | 1,210 | 186 | 186 | 213 |
| Third | 905 | 266 | 266 | 264 |
| Fourth | 868 | 179 | 179 | 196 |
| Fifth | 864 | 531 | 530 | 510 |
| Sixth | 852 | 385 | 384 | 389 |
| [All](aggregate.csv) | 8,526 | 2,658 | 2,653 | 2,606 |
| [Shared](shared.csv) | 8,292 | 2,610 | 2,605 | 2,606 |
| [Shared with two or more branch points](subgroups.csv) | 4,644 | 472 | 467 | 523 |

The raw lead depends on coverage. Giving equal weight to each of the 1,685 shared project/function pairs gives UDA 33.12% and IDA 34.45%. IDA had the smaller graph distance on 2,874 shared cases, UDA on 1,720, with 3,698 ties.

[Two builds gained and seven lost exact matches](changes.csv). Four losses came from mp_init_size. In the ARM64 GCC O0 export the new signed test preserves a negative input check, and the minimum size selection became a ternary. The other losses were two builds of multiply_frac and one of json_set_float_serialization_format. The gains came from jitter_buffer_get_another and adler32_combine_. [Graph distances](distances.csv) improved in 122 cases and worsened in 68. Across [1,558 changed listings](listings.csv), gotos fell from 17,989 to 17,819. Total lines increased from 1,052,331 to 1,053,545 and long lines from 5,069 to 5,284. Two existing Parson json_value_free syntax failures remain.

The [local DecBench sample](public.txt) counts functions with any perfect metric. UDA stayed at 91/250 versus IDA at 77/250, or [88 versus 77 on shared functions](paired.json). The [legacy suite](legacy360-summary.txt) gave 174 versus 173 and 173 each on common metrics. These are separate from the graph results. No public submission was made.

[Workspace tests](auxiliary.json) had 476 passes and two ignored. The separate Android i686 O0 quality harness still observes three calls in shared_left where it expects two. The [numeric](numeric.txt) and [small cross-target](small-checks.txt) checks passed. See auxiliary.json for the other native and coverage runs.
