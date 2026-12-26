# Control flow and stack recovery · 14 December 2026

[Protocol and reproduction](README.md) · [Expanded results](expanded.csv) · [Independent results](independent.csv) · [Expanded totals](expanded-summary.txt) · [Independent totals](independent-summary.txt)

The release passed IDA on exact control-flow graph matches on the development corpus. **IDA retained a 33-match lead on the independent sample.** Both sets include repeated builds. The expanded corpus informed development. The independent manifest was fixed before scoring and the first comparison used the same UDA binary for both sets. The two sets should be reported separately.

| Corpus | Cases | Previous UDA | UDA | Hex-Rays 9.4 | UDA minus IDA |
|---|---:|---:|---:|---:|---:|
| Expanded | 2,808 | 634 | 703 | 682 | +21 |
| Independent | 1,019 | 318 | 319 | 352 | −33 |

### Expanded comparison

| Slice | Cases | Previous UDA | UDA | IDA |
|---|---:|---:|---:|---:|
| ARM64 | 1,404 | 302 | 342 | 338 |
| x86-64 | 1,404 | 332 | 361 | 344 |
| GCC | 1,440 | 350 | 394 | 398 |
| Clang | 1,368 | 284 | 309 | 284 |
| O0 | 504 | 210 | 239 | 254 |
| C | 1,368 | 235 | 249 | 278 |
| C++ | 1,440 | 399 | 454 | 404 |
| No source branching nodes | 754 | 427 | 427 | 423 |
| One | 471 | 150 | 185 | 144 |
| Two or more | 1,583 | 57 | 91 | 115 |

UDA gained 69 exact matches across 26 project/function pairs and lost none. Of these gains, 55 came from the two C++ projects. The lead of 0.75 percentage points had a descriptive cluster bootstrap interval from −0.74 to +2.41 points. That interval includes zero, and prior tuning on this corpus further limits generalization. Of the 2,808 graph distances, 153 improved and 73 worsened. Among the 2,705 cases both tools could score, UDA matched 694 and IDA matched 682. IDA had a smaller graph distance on 1,056 and UDA on 577. A lead on exact matches can coexist with larger errors elsewhere.

The expanded run reused the original IDA listings and scores. The prior [signature normalization check](../holdout/README.md) increased IDA's raw count to 685. The primary comparison preserves the previous protocol. Clang accepted all 2,808 UDA exports for syntax. Median returned listing length stayed at 54 lines for UDA versus 29 for IDA. Gotos fell from 11,551 to 11,522 in UDA, compared with 7,968 in IDA.

### Independent comparison

| Slice | Cases | Previous UDA | UDA | IDA |
|---|---:|---:|---:|---:|
| ARM64 | 510 | 159 | 159 | 175 |
| x86-64 | 509 | 159 | 160 | 177 |
| bzip2 | 202 | 53 | 52 | 63 |
| JsonCpp | 432 | 220 | 221 | 228 |
| zlib | 385 | 45 | 46 | 61 |
| O0 | 412 | 166 | 167 | 173 |
| O2 | 281 | 68 | 68 | 78 |
| Os | 326 | 84 | 84 | 101 |
| Two or more branch nodes | 619 | 39 | 40 | 48 |

Local IDA ran on all 36 new builds. UDA gained four exact matches and lost three across 1,019 cases. Of 1,010 shared UDA graphs, 32 distances improved and 23 worsened. UDA produced 1,010 graphs and IDA produced 1,008. On the 999 cases with both graphs, UDA led on distance in 190 and IDA in 418. UDA had 318 exact matches in this subset against 352 for IDA. Across all cases, the gap was −3.24 percentage points, with a descriptive cluster bootstrap interval from −6.69 to −0.30 points.

Clang accepted 999 UDA listings in each version. Nine exports were missing, and 11 failed syntax checks, mostly invalid subscripts. Fixing export coverage alone would have limited effect. Of the 49 IDA-only matches, 48 already passed UDA syntax checks. The 12 builds of default_bzfree account for 12 of these misses. For example, IDA recognizes a void free wrapper where UDA infers an integer return and an unresolved call. Import resolution and propagation of void signatures deserve further investigation on other programs.

Readability is a separate issue. UDA's goto count fell from 1,366 to 1,357 and lines over 120 characters fell from 6,787 to 6,645. IDA had 1,061 gotos and 62 long lines. The returned median was 52.5 lines in UDA versus 33 in IDA. These are formatting indicators. They do not establish which output a human would understand faster.

### Implementation and checks

- Folded nested guards with shared false destinations, preserving the order and conditional execution of intermediate assignments. Recovered diamonds from single-iteration loops and shared stack-object return loads.
- Added private AArch64 spill recovery for fixed frames. A path search rejects reads reachable before a write. The pass rejects ambiguous aliases and overlapping widths, and forwards unchanged scalar parameters through joins.
- Recovered early returns from shared cleanup labels and terminal loop exits, skipping nested loops. Adjacent identical switch arms can share a body only if control cannot fall through it.
- The new transformations primarily run on the structured C export. These conservative pattern-based passes leave general irreducible graphs and whole-program SSA unresolved. The native pseudocode view can differ.
- Seven controlled rewrites compare effect traces and returns across 65,536 inputs each at O0 and O2. Separate direct execution checks compile eight small source functions on two architectures. The first run scored 14/16 for UDA and 16/16 for IDA. Two UDA x86 listings retained unresolved conditions and were counted as misses. After recovering zero tests for nonzero constant shifts, both tools passed 16/16. Those fixtures are development checks. No third-party decompiled program was executed.

### Final build check

All 406 release analysis tests passed. The shift correction was developed on the controlled execution fixtures after scoring the independent sample. Rerunning the x86 subset of both comparisons and retaining the unchanged ARM64 records gave the same exact matches. The [final expanded results](expanded-final.csv) show 156 graph distances improved and 81 worsened versus the previous UDA release. The [expanded audit](expanded-final.txt) confirms all 2,808 still passed syntax checks. The [independent audit](independent-final.txt) returned identical per-case metrics to the first independent run.

### Frozen artifacts

- Previous UDA SHA-256 `28b1319140d30ede25c1782ad3beac2c971ed2e7f5bc1c64b3ff8a2b21f26904`
- Primary UDA SHA-256 `e09d1c0dfc18412157a84727642369701876b53dd8fc93dc3dd02f9ea193da33`
- Follow-up UDA SHA-256 `5480ec395a30bb76712776e46237596b25973f8e15e89909fe6dfbf2633f9d60`
- Independent selection SHA-256 `56f2af7d1f1c3c461072d6a6d7511627be68bf73c6a2c738e90047440b853d3c`
