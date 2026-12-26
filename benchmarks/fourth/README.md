# Floating-point and SIMD evaluation

14 December 2026 · [Per-matrix totals](aggregate.csv) · [Numerical tests](numeric.txt) · [Follow-up blind study](../fifth/README.md)

## Final replay across all six graph matrices

**IDA led by 91 matches.** UDA matched 2,126 of 7,674 cases (27.70%) and IDA matched 2,217 (28.89%). The UDA baseline matched 2,150. This aggregate combines development sets and replays after inspecting both new studies. It describes these builds and cannot estimate performance on arbitrary software.

| Matrix | Cases | Earlier UDA | Final UDA | IDA | Assembly fallbacks before → after |
|---|---:|---:|---:|---:|---:|
| [Expanded](expanded.csv) | 2,808 | 710 | 711 | 682 | [1,171 → 419](expanded-coverage.txt) |
| [First independent](previous.csv) | 1,019 | 335 | 335 | 352 | [764 → 142](previous-coverage.txt) |
| [Second independent](second.csv) | 1,210 | 175 | 172 | 213 | [1,326 → 218](second-coverage.txt) |
| [Box2D, MPack and libogg](third.csv) | 905 | 248 | 246 | 264 | [7,550 → 61](third-coverage.txt) |
| [JPEG, KissFFT and Recast](replay.csv) | 868 | 174 | 166 | 196 | [15,454 → 112](replay-coverage.txt) |
| [Raymath and SpeexDSP](../fifth/replay.csv) | 864 | 508 | 496 | 510 | [19,944 → 111](../fifth/replay-coverage.txt) |
| Total | 7,674 | 2,150 | 2,126 | 2,217 | 46,209 → 1,063 |

The [paired counts](coverage.py) measure explicit calls to `uda_opaque` in C exports. That count fell by 97.7%. Listings containing at least one such call fell from 1,898 to 481. Repeated builds contribute repeated instructions. This does not measure the percentage of the ISA supported. The counts include fallback changes caused by different rendering paths.

The gap between lifting and graph recovery is visible in the data. In 106 cases where IDA matched, earlier UDA missed and the earlier listing contained assembly, 87 now have no assembly fallback. Only one became an exact graph match. All 23 previously identified Box2D cases lost every assembly fallback and all 23 still miss the source graph.

The sole new exact match was `mp_set_double` in one build. There were 25 regressions. Eight are builds of `rcCalcGridSize`, three of `EstimatePower` and two of `SetMinLength`. In these examples, explicitly modeling invalid conversions, saturation and floating-point minimum or maximum adds comparisons and conditional expressions where the prior listing contained an opaque instruction. Control-flow graph distance can penalize those expressions. It also ignores many wrong computations. For 7,446 cases where both graphs were available, UDA had the lower distance on 1,463 and IDA on 2,811.

Clang accepted 7,668 final exports. Four failures in the JPEG, KissFFT and Recast matrix involve indexing and an undeclared type name. Two SpeexDSP failures involve missing locals. All six also failed before this work. The [aggregate script](report.py) verifies that reference scores and case identities agree across the two fresh studies and their replays.

### Where the remaining gap sits

The [subgroup counts](subgroups.csv) point to two different problems. Of the 25 lost matches, 21 came from functions with no source branching nodes. The largest overall deficit sits in functions with two or more branching nodes.

| Source branching nodes | Cases | UDA | IDA | UDA minus IDA |
|---|---:|---:|---:|---:|
| None | 2,066 | 1,454 | 1,458 | −4 |
| One | 1,219 | 349 | 331 | +18 |
| Two or more | 4,389 | 323 | 428 | −105 |

The next coverage work should carry floating-point types through calls and SSA joins, then simplify predicates while retaining unordered and conversion behavior. The numerical tests provide regression checks for those transformations. Complex control-flow recovery remains the larger opportunity for the graph score.

## Additional checks

[Auxiliary results](auxiliary.json) cover the release test suite, known-source programs, the synthetic independent fixtures, loop execution and static coverage scans. There were 451 passing tests and two ignored desktop stress tests. The earlier opaque-instruction fixtures now use a scaled conversion so they still test unknown-instruction barriers. The unscaled conversion has a separate positive test for preserving an unrelated call result.

Three 64-bit target configurations completed the known-source quality harness. An extra i686 Linux Android run failed the expected call count for `shared_left` at O0. Both the earlier binary and the final binary produced identical listings and counted three calls where the harness expects two. The extra call targets the next instruction and is followed by a pop to obtain the program counter. This is a 32-bit call classification limitation. The unsuccessful run is excluded from the 64-bit totals.

## What changed

The Rust lifter now tracks IEEE bit patterns in ARM64 and x86 SIMD registers, including scalar operations, packed arithmetic, widening and narrowing, signed and unsigned conversions, fused operations, comparisons, shuffles and lane moves. SSE scalar writes distinguish preserved upper lanes from zeroing loads. ARM64 conditional comparisons preserve the fallback NZCV value. The exporter lowers supported operations to GNU C11 using unions, builtins and fixed-width vector types. Assembly remains visible for unsupported instructions.

A single-block leaf with recoverable inputs can have a typed scalar signature. Vector parameters and results can use 128-bit raw bit carriers. These carriers serve testing and analysis and do not establish a native calling convention. More complex functions use a register listing with a warning when the FP calling convention remains uncertain. The scalar SSA pipeline cannot yet model the full vector state. Missing call arguments, unknown returns, unresolved entry registers and longer listings remain important limitations.

## Public and legacy benchmarks

| Sample | Rule | UDA | IDA |
|---|---|---:|---:|
| [Public DecBench](summary.json) | At least one available metric perfect | 91 / 250 | 77 / 250 |
| [Public, paired](paired.json) | At least one shared metric perfect | 88 / 243 | 77 / 243 |
| [Legacy comparison](legacy360-summary.txt) | At least one available metric perfect | 173 / 360 | 173 / 360 |
| [Legacy, paired](legacy360.csv) | At least one shared metric perfect | 172 / 360 | 173 / 360 |

The IDA column on the public set comes from the published kit. The shared comparison uses metrics available to both tools per target. UDA won the common graph measure 78 to 68, tied on perfect type matches at 15 and lost on perfect byte matches 0 to 4. [Raw syntax and instruction checks](small-checks.txt) cover the 250 public exports, targeted cross-compilation fixtures and the ARM sample. Final re-extraction matched the scored public and legacy listings byte for byte. No results were submitted.

## First blind study

[Manifest](manifest.json) · [Scores](blind.csv) · [Audit](blind-summary.txt) · [Coverage](blind-coverage.txt)

| Project | Cases | Earlier UDA | Blind UDA | IDA 9.4 |
|---|---:|---:|---:|---:|
| libjpeg-turbo transforms and utilities | 312 | 58 | 58 | 58 |
| KissFFT | 124 | 31 | 31 | 37 |
| Recast | 432 | 85 | 78 | 101 |
| All | 868 | 174 | 167 | 196 |

IDA led by 29 exact graph matches in the first blind run. UDA matched 12 cases IDA missed and IDA matched 41 UDA missed. Among 864 cases with graphs from both, UDA had lower graph distance on 168 and IDA on 295. A descriptive 95% cluster bootstrap interval for the UDA minus IDA difference was −6.32 to −0.73 percentage points. The new build still had the same four syntax failures as the earlier UDA build.

The sample used 36 stripped ARM64 and x86-64 Linux ELF builds with GCC 12 and Clang 14 at O0, O2 and Os. There are 146 distinct project and function names. JPEG initially had no eligible functions because whole-file source graph extraction failed. Before scoring, the selector applied the existing function-body extraction procedure to JPEG. All 556 previously selected cases were unchanged. The resulting 868-case manifest was locked before comparisons. See the [source hashes](sources.sha256), [build script](build.sh), [selection code](../holdout/select_matrix.py) and [baseline protocol](../holdout/METHOD.md).

The [second blind study](../fifth/README.md) was selected after the first one informed further development. It used a different UDA build, with separate results. These projects had no prior scores in this evaluation series. Outside exposure is unknown.

## Reproduction

Use macOS with Rust, Clang, the local tools and dependencies described in the [matrix protocol](../holdout/METHOD.md), and a licensed IDA installation for reference runs. To reproduce a source study, choose fourth or fifth and use a clean directory under target. The graph extractor uses trusted local Python graph caches. Supply a previously built baseline as BASELINE.

```sh
cargo build --release --locked -p uda
S=fourth
P=/tmp/uda-db-env/bin/python
mkdir -p target/check-$S
cp "$BASELINE" target/check-$S/baseline
cd target/check-$S
B=../../benchmarks
bash "$B/$S/prepare.sh"
cmp manifest.json "$B/$S/manifest.json"
"$P" "$B/holdout/run.py" old --baseline
"$P" "$B/holdout/run.py" ida
"$P" "$B/second/replay.py" ../release/uda
"$P" "$B/fourth/coverage.py" .
```

For the numerical tests, run the following from the repository root. Only these self-contained test kernels and other controlled test fixtures are executed. The library comparison measures graph similarity. Both tools receive addresses. IDA can request creation at a supplied address, which occurred on 55 cases in the first study and 154 in the second.

```sh
mkdir -p target/check-arithmetic
cd target/check-arithmetic
python3 ../../benchmarks/fourth/fixtures.py ../release/uda
```

The [assembly generator](fixtures.py) builds 101 kernels. The [arithmetic oracle](check.c) checks 65,536 input groups per kernel at O0 and O2 with contraction disabled. Inputs include random bit patterns, signed zeros, subnormals, infinities and NaNs. The checks compare numerical results and lane bits where appropriate. They do not establish preservation of all NaN payloads, FP exception state, traps, non-default rounding modes or behavior across arbitrary calls. The same tests passed with Clang undefined-behavior sanitization at O2. GCC accepted the exported code in syntax-only mode.

| Build | SHA-256 |
|---|---|
| First blind | `d5233a7b683ea69df29313c1ba790cfe5492b71275ec4848cdc86e70cf22c571` |
| Second blind | `2e530b1d1db9ce4d80b2e56374ca8fbecedac513eac3610f8fb456f309bcf801` |
| Final replay | `7a950076915e20bc543babadea22e5208b924e55224dacad92c4e07a3c4f20e2` |

Earlier UDA results for the first three development matrices are the previously recorded builds with hash prefix 8544af8a. The third independent sample and both new studies use the later baseline with hash prefix f2a4aebb. Historical IDA results are reused for the same inputs and verified against the archived scores. Scores for identical listing files can be reused. Syntax checks are run again.
