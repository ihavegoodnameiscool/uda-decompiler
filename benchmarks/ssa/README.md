# Scalar floating-point SSA and control-flow evaluation

14 December 2026

**IDA leads by 68 exact graph matches.** UDA gained 23 matches on the six paired graph replays and retained every previous match. This closes 25.3% of the previous 91-match deficit. The comparison uses a supplied function address for each tool and the same inputs as the [prior evaluation](../fourth/README.md). These are development replays with repeated builds. They cannot establish general superiority or measure semantic equivalence.

## Combined graph results

| Matrix | Cases | Earlier UDA | Current UDA | IDA |
|---|---:|---:|---:|---:|
| [Expanded](expanded.csv) | 2,808 | 711 | 711 | 682 |
| [First independent](previous.csv) | 1,019 | 335 | 336 | 352 |
| [Second independent](second.csv) | 1,210 | 172 | 176 | 213 |
| [Box2D, MPack and libogg](third.csv) | 905 | 246 | 246 | 264 |
| [JPEG, KissFFT and Recast](fourth.csv) | 868 | 166 | 174 | 196 |
| [Raymath and SpeexDSP](fifth.csv) | 864 | 496 | 506 | 510 |
| [Total](aggregate.csv) | 7,674 | 2,126 | 2,149 | 2,217 |

642 UDA listings changed. [Graph edit distance to the source](distances.csv) fell in 151 cases and rose in 23. Among the 7,446 cases with a graph for both tools, UDA was closer to source in 1,473 and IDA was closer in 2,764. Ties account for the remaining 3,209. All 7,674 UDA C exports passed Clang syntax checks. The six previously failing cases now preserve cross-block constants, use explicit memory accesses for pointer values stored in integer stack slots, or declare single-bit flags as booleans.

The [subgroup breakdown](subgroups.csv) explains where the gap remains. Eight of the gains came from different builds of the same grid-size calculation. The [per-function changes](fourth-coverage.txt) identify those repeats.

| Source branch points | Cases | Earlier UDA | Current UDA | IDA |
|---|---:|---:|---:|---:|
| None | 2,066 | 1,454 | 1,473 | 1,458 |
| One | 1,219 | 349 | 349 | 331 |
| At least two | 4,389 | 323 | 327 | 428 |

The C listings have 47 fewer gotos and 3,575 fewer lines overall. Lines longer than 120 characters rose from 5,009 to 5,078. Some low-level conversions and NaN handling are still verbose. Unsupported mixed scalar and packed computations retain the register representation. See [implementation and bounds](../../docs/decompiler.md#scalar-floating-point-ssa).

## Other benchmarks

- [Local DecBench sample](public.txt) scored 91 of 250 for UDA and 77 for the published IDA results under the any-perfect-metric rule. UDA's total was unchanged. The [shared comparison](paired.json) scored 88 versus 77 on 243 targets. Individual perfect counts for graph, type and byte metrics were 80, 17 and 2 for UDA versus 68, 15 and 4 for IDA. Availability differs by tool. No public leaderboard submission was made.
- [Legacy 360](legacy360-summary.txt) scored 174 for UDA and 173 for IDA under the same any-perfect rule. Restricting each case to common metrics gives 173 each. The previous UDA run scored 173 overall. These results use a different measure from the six graph matrices.
- [Additional fixtures](small-checks.txt) passed all 16 semantic cases for each tool and all 16 UDA cross-target syntax cases. The stripped ELF and Thumb checks also passed.
- [Native harnesses](auxiliary.json) cover 12,800 generated functions with 128,000 return checks, 331,776 development and holdout checks, 189,440 loop listings, the three 64-bit quality configurations and four static coverage scans. The extra i686 Linux Android harness still fails at O0 on the call count for shared_left, with three calls observed and two expected. The baseline shows the same issue. Its results are excluded from the completed quality runs.

## Numerical validation

The [new generator](fixtures.py) builds 32 controlled ARM64 and x86-64 functions and exports them using UDA. The [oracle](check.c) checks the [generated C](flow-output.c) against explicit arithmetic and branch outcomes. It exercises single-use and shared values, critical edges, loop-carried values, nested conditionals, comparison snapshots, 14 ARM64 predicates and eight SSE branch conditions. The 22 comparison tests choose distinct constants to make unordered outcomes observable. The [prior generator](../fourth/fixtures.py) independently covers 101 scalar and vector kernels.

Both sets passed 65,536 input groups per kernel at O0, O2 and O2 with undefined-behavior sanitization. Arithmetic uses disabled FP contraction. The scalar oracle compares bits including signed zero and treats two NaNs as matching. This leaves payload fidelity, traps, floating-point exception state and non-default rounding modes unverified. Only controlled generated fixtures were executed. See the [test log](numeric.txt).

From the repository root, rebuild and reproduce the arithmetic runs with the following commands.

```sh
cargo build --release --locked -p uda
mkdir -p target/ssa-arithmetic
cd target/ssa-arithmetic
python3 ../../benchmarks/fourth/fixtures.py ../release/uda
clang -std=gnu11 -O2 -ffp-contract=off -Werror=uninitialized -fsanitize=undefined -fno-sanitize-recover=undefined -I. ../../benchmarks/fourth/check.c -o sanitized
./sanitized
python3 ../../benchmarks/ssa/fixtures.py ../release/uda
```

## Audit

The [replay runner](../second/recheck.py) regenerated UDA outputs for each input and reused earlier scores for byte-identical listings. Historical IDA 9.4 scores were reused for the same manifests. The [verifier](../fresh/verify.py) checks address sets, hashes and prior scores with `--latest --fp`. Run `python3 benchmarks/ssa/report.py` from the repository root to validate the archived baseline values and regenerate the totals.

| Build | SHA-256 |
|---|---|
| Previous | `7a950076915e20bc543babadea22e5208b924e55224dacad92c4e07a3c4f20e2` |
| Initial scoring | `52da940d206b427fe7f145ceecd02609221db83a14c86540d0fd095d4d1eb654` |
| Final CLI | `0b99753b5bc6ffe5f6f73984ff28be10da6ac54280e4bb0e0a46775082a6e2e3` |

After the scoring build, the CLI gained the floating-point SSA dump and the renderer began publishing constants before visiting a lower-address use. The [final build check](final-check.txt) regenerated all six graph matrices plus the legacy, public and small semantic samples. Their C exports were byte-identical to the scored build, so the same scores apply. The [example dump](example-ssa.txt) shows the selected value before and after a join. Some loop merges still carry redundant copies when two paths forward the same loop-dependent phi.
