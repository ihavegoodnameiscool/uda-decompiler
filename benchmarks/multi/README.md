# Multi-branch recovery

14 December 2026

The corrected build gained four exact matches on the six development suites. The [new Parson and TinyExpr holdout](../sixth/README.md) showed no change in exact matches. The [implementation](../../docs/decompiler.md#recovering-shared-exits) recovers shared exits, preserves conditional setup and isolates copied cleanup declarations.

| Comparison | Cases | Prior UDA | Revised UDA | IDA |
|---|---:|---:|---:|---:|
| [Six development suites](aggregate.csv) | 7,674 | 2,269 | 2,273 | 2,217 |
| [Both graphs available](shared.csv) | 7,446 | 2,221 | 2,225 | 2,217 |
| [At least two source branch points](subgroups.csv) | 4,389 | 399 | 403 | 428 |
| [New projects](../sixth/summary.csv) | 852 | 385 | 385 | 389 |
| New projects with at least two branch points | 347 | 69 | 69 | 95 |

A match means zero graph edit distance to the source. Missing graphs score zero. The six replays reused frozen IDA results. The new set ran IDA 9.4 locally. Across all seven sets the revised build leads 2,658 to 2,606. Restricting the comparison to the 8,292 cases with graphs from both tools brings that to 2,610 versus 2,606. The difference is sensitive to project mix. For example, [leaving pugixml out](leave-one-out.csv) gives IDA a 50-match lead on the shared development cases. Weighting each of the 1,519 development project/function pairs equally yields 31.72% for UDA versus 31.87% for IDA.

## What changed

The [four gains](changes.csv) were two miniz file readers, Recast's log routine and SpeexDSP's sinc. No prior exact matches were lost. Among [57 changed exports](listings.csv), 55 moved closer to the source graph and two moved further away. The [two regressions](distances.csv) are YAML emitter routines. Single-pass loops fell from 2,070 to 2,031 and gotos fell from 17,086 to 17,081. Duplicated cleanup contributed to the increase of 355 lines. All 7,674 development exports passed syntax checking.

## Validation

The [tests](../../crates/uda-analysis/src/structure/reconstruct/tests.rs) compare six additional before-and-after examples at O0 and O2 on 65,536 inputs each, checking return values and ordered call traces. The first candidate introduced 17 development syntax or export failures and two additional holdout failures. The corrected build restored all 19. Two pre-existing holdout syntax failures remain.

The [local DecBench sample](public.txt) stayed at 91 versus 77 and the [legacy sample](legacy360-summary.txt) at 174 versus 173, or 173 each using common metrics. These count any perfect metric and are separate from the seven graph comparisons. The [numerical tests](numeric.txt) and [cross-target checks](small-checks.txt) passed. [Workspace and native results](auxiliary.json) include 469 tests passed and two ignored. The separate i686 Android O0 configuration still fails the shared_left call count, with three observed versus two expected.

Run the following from the repository root to audit the archived rows. The verified release binary SHA-256 was `1ff541895a031366e6e42119f95ac666c01f5782bb1ec0b5580cf9298e9e9d20`.

```sh
python3 benchmarks/multi/report.py
python3 benchmarks/sixth/report.py
cargo test --release --locked --workspace --tests --no-fail-fast
```

To reproduce the six development runs with the local inputs, use [recheck.py](../second/recheck.py) in a separate empty directory per suite, passing the release CLI, the corresponding prior control-flow directory and `--latest --control`. Run [listings.py](listings.py) on the six output directories in matrix order.
