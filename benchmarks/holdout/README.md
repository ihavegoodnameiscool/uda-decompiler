# UDA and Hex-Rays 9.4 · expanded evaluation

[Latest expanded and independent comparison](../fresh/report.md) covers the subsequent region and spill recovery work.

[Control flow and C export replay](flow-report.md) compares the revised UDA build against this frozen baseline.

14 December 2026 · [Protocol and reproduction](METHOD.md) · [Per-case results](results.csv) · [Summary](summary.txt) · [Diagnostics](diagnostics.txt)

**IDA led by 137 exact graphs on 2,808 cases.** UDA scored 545 (19.41%), versus IDA's 682 (24.29%). The previous build scored 546. These are graph matches on compiled variants of 439 project/function names. They measure one structural property. They do not measure overall decompiler quality.

| Cases | Count | Previous UDA | UDA | IDA |
|---|---:|---:|---:|---:|
| All | 2,808 | 546 | 545 | 682 |
| AArch64 | 1,404 | 251 | 250 | 338 |
| x86-64 | 1,404 | 295 | 295 | 344 |
| C | 1,368 | 206 | 205 | 278 |
| C++ | 1,440 | 340 | 340 | 404 |
| GCC | 1,440 | 305 | 305 | 398 |
| Clang | 1,368 | 241 | 240 | 284 |
| O0 | 504 | 146 | 145 | 254 |
| O1 | 576 | 102 | 102 | 114 |
| O2 | 576 | 91 | 91 | 93 |
| O3 | 576 | 75 | 75 | 77 |
| Os | 576 | 132 | 132 | 144 |
| No source branch nodes | 754 | 417 | 417 | 423 |
| One | 471 | 110 | 110 | 144 |
| Two or more | 1,583 | 19 | 18 | 115 |

The compiler, architecture and branch breakdowns overlap. The two-or-more group accounts for 97 of the 137 net missing matches. O0 accounts for 109. Both tools score low at O2 and O3. A small difference there gives little evidence of broadly correct recovery.

## Paired checks

- Both tools matched 517 cases. UDA alone matched 28 and IDA alone matched 165. Both missed 2,098.
- UDA's native C exporter rejected 176 listings, including 162 on ARM64. IDA returned no output on 28 cases. It needed supplied entry points on 332 cases. No UDA timeouts occurred.
- Of the 2,543 cases with usable graphs from both tools, UDA matched 536 and IDA matched 667. UDA had lower edit distance on 482, IDA on 1,137, with 924 ties. Coverage explains only a small part of the gap in exact matches.
- The graph parser failed on 75 IDA exports. A [separate sensitivity check](diagnose.py) removed user calling-convention and register annotations from IDA signatures. This recovered 29 more graphs and three additional hits, for 685. Primary scores use the original outputs.
- Relative to the previous UDA build, 10 shared graph distances improved, 36 worsened and 2,586 stayed the same. The single lost exact match was ARM64 Clang O0 LibYAML yaml_parser_remove_simple_key. Its nested tests became a short-circuit expression. This changed structural similarity. The test did not establish runtime equivalence for this function.
- Median lines per returned listing were 51 previously, 50 now and 29 for IDA. UDA shortened 229 listings and lengthened 236. These counts include declarations. The improvement on the development set did not generalize consistently.

## Development regression set

[Original report](../blind/README.md) · [New results](recheck.csv) · [Detailed totals](recheck.txt)

| Metric | Previous UDA | UDA | IDA |
|---|---:|---:|---:|
| Any perfect metric out of 360 | 164 | 166 | 173 |
| Exact graphs | 160 | 162 | 168 |
| Perfect type scores | 15 | 15 | 18 |
| Perfect assembly scores | 9 | 9 | 17 |
| Mean assembly similarity among outputs | 24.1% | 25.7% | 34.7% |
| Median lines | 52 | 44 | 19 |

The two gains were cJSON_InsertItemInArray and LZ4F_compressBound at O0. No previous any-perfect hits were lost. This set informed development and uses a different scoring rule from the expanded set.

## Scope

This iteration adds nested predicate and shared exit simplification, loop entry guards, conservative register liveness with loop backedges and joins, private frame cleanup, and bounded pointer-use propagation through acyclic direct callees. It does not provide complete irreducible region restructuring, a general whole-program C++ or union type solver, or a proof of equivalence. The compiled synthetic tests compare fixed arithmetic and conditional fixtures plus side-effect traces. No external test program was executed.
