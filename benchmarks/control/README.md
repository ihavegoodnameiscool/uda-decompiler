# Control-flow recovery results

14 December 2026

UDA gained **120 exact graph matches** and kept all 2,149 previous matches. The margin moved from **68 behind to 52 ahead** on the full replay. On the 7,446 cases with graphs from both tools, UDA finished **four ahead**. UDA has 48 perfect scores among the 228 cases where the IDA graph is unavailable. That accounts for the difference between the two comparisons.

| [Matrix](aggregate.csv) | Cases | Earlier UDA | Current UDA | IDA |
|---|---:|---:|---:|---:|
| [Expanded](expanded.csv) | 2,808 | 711 | 775 | 682 |
| [First independent](previous.csv) | 1,019 | 336 | 336 | 352 |
| [Second independent](second.csv) | 1,210 | 176 | 184 | 213 |
| [Box2D, MPack and libogg](third.csv) | 905 | 246 | 266 | 264 |
| [JPEG, KissFFT and Recast](fourth.csv) | 868 | 174 | 178 | 196 |
| [Raymath and SpeexDSP](fifth.csv) | 864 | 506 | 530 | 510 |
| **Full replay** | **7,674** | **2,149** | **2,269** | **2,217** |
| **[Both graphs available](shared.csv)** | **7,446** | **2,103** | **2,221** | **2,217** |

## Where the gains came from

The [120 gains](changes.csv) cover 38 distinct project and function name pairs. Three pugixml accessors account for 42 gains across compilers and optimization levels. Their output retains the outer null guard and gives the conditional result an explicit width or pointer type. A graph score can depend on that representation. Bounded copies in the YAML reader added 11 matches. Square-root fast paths contributed 21 matches where the source had no branch.

**The lead is sensitive to project mix.** On [omitting one project at a time](leave-one-out.csv), IDA takes the lead in four of 18 shared-graph comparisons. Omitting pugixml alone puts IDA 54 ahead. Weighting each of the 1,519 project and function pairs equally across its builds gives UDA 31.69% and IDA 31.87%. On the 1,505 pairs with shared graphs, the corresponding rates are 31.74% and 32.82%.

| [Source branch points](subgroups.csv) | Cases | Earlier UDA | Current UDA | IDA |
|---|---:|---:|---:|---:|
| None | 2,066 | 1,473 | 1,494 | 1,458 |
| One | 1,219 | 349 | 376 | 331 |
| Two or more | 4,389 | 327 | 399 | 428 |

The gap on functions with at least two source branch points fell from 101 to 29. This group includes a radix sort, bit-counting loops, several optional buffer writes and a sequence of floating-point selections. On the overlapping cases across all groups, UDA was closer to the source graph in 1,584, IDA in 2,637 and both tied in 3,225. These results leave a clear gap on more complex graphs.

The [listing comparison](listings.csv) found 619 changed exports, 68 fewer unconditional loops, 101 fewer flag placeholders and one additional goto. The number of assertion calls stayed the same. [Graph edit distance](distances.csv) improved in 269 cases and worsened in 24. All 7,674 UDA exports passed Clang syntax checking. The [implementation notes](../../docs/decompiler.md#conditional-exits-and-shared-comparisons) describe the checks on each rewrite.

## A loop before and after

In the ARM64 Clang O2 build of `mp_count_bits` at `0x4093d0`, the previous C export put the shift, count update and exit condition in the same expression.

```c
if (loaded3 == 0) return product;
while ((shifted = loaded3 >> 1), (product += 1), !(!(loaded3 > 1))) {
    loaded3 = shifted;
}
return product;
```

The new export uses a single test. Both versions count the last bit. The old loop leaves the final nonzero word in `loaded3`, so this rewrite requires the word to be dead after the loop.

```c
while (loaded3 != 0) {
    product += 1;
    loaded3 >>= 1;
}
return product;
```

## Other comparisons

The local [DecBench sample](public.txt) stayed at 91 of 250 for UDA versus 77 for the published IDA baseline. On [243 shared targets](paired.json), the scores are 88 and 77. The [legacy 360-case sample](legacy360-summary.txt) stayed at 174 versus 173, or 173 each using only common metrics. These two benchmarks count a function when any available metric is perfect. They use different scoring from the graph matrices. No results were submitted externally.

## What the numbers measure

These are development replays of the [previous six matrices](../ssa/README.md). Both tools received the same function addresses. UDA exported each listing again and Clang checked the syntax. A score counts as an exact match when the measured control-flow graph has zero edit distance to the source graph. The graph extractor can distinguish two equivalent C expressions, including casts and conditional expressions. A match does not establish correct arithmetic, types or side effects.

The measured UDA executable has SHA-256 `40af2cb099a1d67de6230be2b73f9e3f193091e5faf6ee56d9b6bddbb8321a4b`. The prior executable has SHA-256 `0b99753b5bc6ffe5f6f73984ff28be10da6ac54280e4bb0e0a46775082a6e2e3`.

The comparison reuses the frozen IDA listings and scores. The replay harness also reuses a UDA score file when the entire build's listings are byte-identical to the earlier version. The [verifier](../fresh/verify.py) checks binary hashes, address sets, baseline values and syntax records. The full-set score gives no credit for a missing graph. The [shared comparison](shared.csv) excludes missing graphs on either side. The [listings audit](listings.csv) counts generated constructs before graph extraction.

## Execution checks

- [Eleven control-flow examples](../../crates/uda-analysis/src/structure/reconstruct/tests.rs) compare original and transformed C for 65,536 inputs each at both O0 and O2. The checks compare return values and traces of calls with side effects. Separate tests cover shared entries, live variables, early exits, switch labels and unordered comparisons.
- Two bounded-copy fixtures check 729 combinations each at O0 and O2, comparing call arguments and the complete sequence of stores. [Square-root fixtures](../../crates/uda-analysis/src/fp/math_tail.rs) check the ARM64 and x86-64 recognition conditions and execute exported ARM64 scalar C for both widths on signed zero, subnormals, NaN, infinities, negative inputs and positive inputs.
- [Arithmetic and floating-point fixtures](numeric.txt) passed 65,536 input groups for each of 101 arithmetic kernels and 32 SSA kernels at O0, O2 and O2 with undefined-behavior sanitization. GCC also accepted both generated C files.
- [Cross-target fixtures](small-checks.txt) passed the 16 execution cases for both tools and the 16 UDA syntax cases, plus the stripped ELF and Thumb checks.
- [Native checks](auxiliary.json) cover 12,800 generated functions, 331,776 development and holdout checks, 189,440 loop listings, three 64-bit quality configurations and four static coverage runs.
- The additional i686 Android quality run still stops at O0 on `shared_left`. The compiler emits a call to the very next instruction and a pop to obtain the program counter, then two calls to other functions. UDA counts three calls and the harness expects two. This also occurred in the previous run. The failed configuration is excluded from the three completed quality configurations.

## Reproducing the checks

Run the following from the repository root. The aggregate report uses the archived CSVs. The tests compile only local fixtures.

```sh
python3 benchmarks/control/report.py
cargo test --release --locked --workspace --tests --no-fail-fast
cargo build --release --locked -p uda -p uda-desktop
```

To repeat the graph measurements with the local benchmark inputs, use a separate empty output directory for each prior matrix. Run [recheck.py](../second/recheck.py) there with the CLI path, the previous matrix directory and `--latest --ssa`. The DecBench Python environment and existing source graphs are required. To regenerate the listings audit, pass the six completed replay directories to [listings.py](listings.py) in matrix order.
