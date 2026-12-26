# Return values, terminal calls and loop recovery

14 December 2026

[Implementation and limits](../../docs/decompiler.md#return-values-non-returning-guards-and-loop-exits) · [Frozen binaries and manifest hashes](../eighth/README.md) · [Comparison](comparison.csv)

## Exact graph matches

The eight earlier suites reuse the archived IDA rows. Both UDA builds and local IDA ran on the [new holdout](../eighth/summary.csv) after the candidate was frozen. No holdout replay is included. Full counts treat missing graphs as misses. Shared counts require a measured distance for both current UDA and IDA. Complex means at least two source branch points.

| Programs | Cases | Prior UDA | UDA | IDA |
|---|---:|---:|---:|---:|
| Eight earlier suites | 9,232 | 2,910 | 2,953 | 2,893 |
| Earlier, shared | 8,991 | 2,862 | 2,905 | 2,893 |
| Earlier, shared complex | 4,939 | 534 | 538 | 585 |
| New holdout | 718 | 270 | 270 | 294 |
| Holdout, shared | 701 | 264 | 264 | 294 |
| Combined | 9,950 | 3,180 | 3,223 | 3,187 |
| Combined, shared | 9,692 | 3,126 | 3,169 | 3,187 |
| Combined, shared complex | 5,284 | 585 | 589 | 661 |

With missing graphs counted as misses UDA leads by 36. IDA leads by 18 on shared cases and has the smaller graph distance on 3,276 cases to UDA's 1,971. Weighting each project/function combination equally on earlier shared cases gives UDA 33.51% and IDA 34.61%. Build variants are correlated.

All [43 gains](changes.csv) came from nine functions. Five libcsv setters gained 20 matches, three getters and checks gained 19 and the SDS integer formatting loop gained four. No earlier exact matches were lost. [Distance](distances.csv) improved on 59 earlier cases and worsened on 13. The [listing audit](listings.csv) found 13 fewer unconditional loops and unchanged goto counts. All 9,232 earlier C exports passed syntax checks, including the previously failing Parson and SDS cases. The holdout had two existing failures in utf8proc. ARM64 GCC Os utf8proc_decompose_char has a call arity conflict. x86-64 GCC Os grapheme_break_simple lacked a C export.

## Independent checks

The [local DecBench sample](public.txt) remained at 91 versus 77 with any perfect metric, or [88 versus 77](paired.json) on shared functions. The [legacy suite](legacy360-summary.txt) stayed at 176 versus 173, or 175 versus 173 on common metrics. These definitions differ from exact graph matches. No leaderboard submission was made.

The [workspace and auxiliary checks](auxiliary.json) recorded 484 passed and two ignored. The separate i686 Android O0 quality harness still counts three calls in shared_left against two expected. [Guards](guards.txt), [wide arithmetic](wide.txt), [numeric kernels](numeric.txt), [small cases](small-checks.txt) and [executable exit tests](exits.txt) passed.

To audit the archived measurements, run the following from the repository root.

```sh
python3 benchmarks/loop28/report.py
python3 benchmarks/eighth/report.py
python3 benchmarks/loop28/compare.py
python3 benchmarks/loop28/exits.py target/release/uda
```

The last command requires macOS and Clang. It compiles an x86-64 library, decompiles four functions and checks the recompiled output at O0 and O2 with UBSan. It redirects abort to a non-returning test handler to verify the null path.
