# Conditional setup and shared exits

14 December 2026

The [C export changes](../../docs/decompiler.md#conditional-setup-and-shared-exits) closed 26 of the 56 missing matches on the seven development suites. The final run gained 26 matches across [18 project/function pairs](changes.csv) without losing an existing exact match. The first candidate gained 27 and lost nine, including eight pointer walks. Preserving separate null checks around reassignments and avoiding further nesting of compound conditions recovered all nine and gave up one gain.

## Graph comparisons

A match means zero graph edit distance from the source graph. Full rows count missing graphs as misses. Shared rows include cases where both UDA and IDA have measured distances. Complex means at least two source branch points. Compiler and optimization variants of one function are correlated.

| Dataset | Cases | Baseline | Final UDA | IDA |
|---|---:|---:|---:|---:|
| [Development](aggregate.csv) | 8,526 | 2,653 | 2,679 | 2,606 |
| [Development, shared](shared.csv) | 8,292 | 2,605 | 2,631 | 2,606 |
| [Development, shared complex](subgroups.csv) | 4,644 | 467 | 493 | 523 |
| [Independent, replay](../seventh/README.md) | 706 | 231 | 231 | 287 |
| [All eight, shared](comparison.csv) | 8,990 | 2,836 | 2,862 | 2,893 |
| All eight, shared complex | 4,939 | 508 | 534 | 585 |

On all 9,232 cases UDA leads 2,910 to 2,893. That lead depends on coverage. On the 8,990 shared cases IDA has the smaller graph distance on 3,107 and UDA on 1,877. IDA also leads 34.45% to 33.39% when weighting each shared development project/function pair equally.

The seven development comparisons reused frozen IDA exports. The [independent run](../seventh/blind.csv) used fresh IDA 9.4 analysis after the first build was frozen. The [corrected replay](../seventh/replay.csv) used the same inputs, IDA rows and baseline. There were no changes in exact matches between these two independent-set runs. Among the newly seen misses, some libcsv setters return an uninitialized register and some getters have an extra else after a non-returning assertion. These are useful leads for further investigation.

## Checks

Across the development suites [201 listings changed](listings.csv), with 22 fewer gotos, 366 fewer lines and one additional long line. [Graph distance](distances.csv) improved in 100 cases and worsened in 98. The [local DecBench sample](public.txt) stayed at 91 versus 77 functions with any perfect metric. [Shared functions](paired.json) scored 88 versus 77. The [legacy suite](legacy360-summary.txt) rose from 174 to 176 versus 173, or 175 versus 173 restricted to common metrics. These measures are separate from exact graph matches.

[Guard tests](guards.txt), [wide arithmetic](wide.txt), [numeric kernels](numeric.txt) and [small cross-target checks](small-checks.txt) passed. [Workspace and auxiliary checks](auxiliary.json) include the separate Android i686 O0 shared_left failure, with three calls observed versus two expected. Two existing Parson json_value_free exports failed syntax checking, and x86-64 GCC Os sdsavail produced no C export. No public submission was made.

Run `python3 benchmarks/cf/report.py`, `python3 benchmarks/seventh/report.py` and `python3 benchmarks/cf/compare.py` from the repository root to audit the archived rows. [Build hashes](../seventh/README.md#reproduction) identify the baseline, first candidate and final replay.
