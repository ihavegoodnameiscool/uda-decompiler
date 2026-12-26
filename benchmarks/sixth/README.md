# Parson and TinyExpr holdout

14 December 2026

**IDA led 389 to 385 on 852 cases.** The first candidate and the prior UDA build had the same exact matches. The corrected UDA build recovered two previously missing exports without changing that score. The approximate 95% interval for the first-run difference was −4.08 to +3.17 percentage points, resampling by project and function name. Two libraries do not represent all programs.

| Subset | Cases | Previous UDA | First UDA | Revised UDA | IDA |
|---|---:|---:|---:|---:|---:|
| Parson | 432 | 181 | 181 | 181 | 195 |
| TinyExpr | 420 | 204 | 204 | 204 | 194 |
| ARM64 | 426 | 195 | 195 | 195 | 178 |
| x86-64 | 426 | 190 | 190 | 190 | 211 |
| At least two source branch points | 347 | 69 | 69 | 69 | 95 |
| All | 852 | 385 | 385 | 385 | 389 |

On the 347 multi-branch cases UDA alone matched 10 graphs and IDA alone matched 36. The gap was 13 on each project. On the simpler functions UDA led 316 to 294. On the 846 cases with two graphs after correction, UDA had lower edit distance in 130 and IDA in 242.

## Selection and scoring

The [manifest](manifest.json) was fixed before work on the new passes and before the first decompiler runs on these inputs. The 24 stripped builds cover both architectures with GCC and Clang at O0, O2 and Os. The existing [selection script](../holdout/select_matrix.py) chooses up to 36 eligible functions per build by hash. There are 180 distinct project/function pairs. Builds of the same function can share a control-flow pattern.

Each tool received the same stripped input and entry addresses. IDA Professional 9.4 ran locally on the new builds. The harness requested starts where required. The [first run](blind-summary.txt) and [correction replay](replay-summary.txt) use the same IDA listings. Exact means a graph edit distance of zero against the source. Missing graphs score zero. C syntax is checked independently. This metric cannot establish equivalent behavior.

The first candidate exported 848 listings accepted by Clang. The correction restored two ARM64 exports of `parse_number_value` and returned syntax coverage to 850. In the two remaining x86-64 exports of `json_value_free`, UDA assigns a void result to an integer. That issue also affects the prior build. The corrected run is a replay because the first results had already been observed.

[First scores](blind.csv) · [Corrected scores](replay.csv) · [Checked subsets](summary.csv) · [Instruction coverage](replay-coverage.txt)

## Reproduction

The [source hashes](sources.sha256) include the original downloads and commit-pinned archives. The source and header files were compared byte for byte. The preparation script uses the pinned versions. In a clean directory under `target`, run `bash ../../benchmarks/sixth/prepare.sh` with the project's local compiler image available. Place the prior UDA executable at `baseline` and the candidate at `uda`. Run `bash ../../benchmarks/sixth/run.sh` with the local DecBench environment and IDA installed. The script checks the selected manifest. To audit the archived rows without rerunning IDA, use `python3 benchmarks/sixth/report.py` from the repository root.

The first candidate SHA-256 was `38b409efcf184cfbb711b86a08764f6a5e80a1a494214d7f70920bf5b69fd7cf`. The corrected build was `1ff541895a031366e6e42119f95ac666c01f5782bb1ec0b5580cf9298e9e9d20`.
