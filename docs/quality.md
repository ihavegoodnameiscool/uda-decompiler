# Decompiler quality

[Findings and benchmark index](../benchmarks/README.md) · [Run the checks](#run-the-checks) · [What the benchmark measures](#what-the-benchmark-measures) · [Reproduce a comparison](#reproduce-a-comparison)

The sections below describe different development snapshots. Counts can change as more functions become eligible for analysis.

## Recovering register listings and simplifying expressions

[Ledger comparison](quality/recover57-ledger.html) · [Every original register fallback](quality/recover57-fallbacks.csv) · [Partial listings](quality/recover57-ledger.csv) · [Method](decompiler.md)

Across 585 UDA functions on Ledger, 22 of 23 register listings now
produce partial SSA. The 535 complete SSA listings remained complete.
The partial count rose from 27 to 49. At 0x100023218 control leaves the
estimated function range at 0x100023280. UDA retains a register listing
and an explicit unresolved transfer there.

The comparison covers 574 common starts. It excludes 11 UDA-only and
92 IDA-only starts. The 218 changed listings include the 22 recoveries.

| Matched Ledger measure | Before | After | IDA |
|---|---:|---:|---:|
| Single-use locals | 1,723 | 1,373 | 1,210 |
| Locals | 7,358 | 7,956 | 6,964 |
| Gotos | 2,165 | 2,078 | 2,195 |
| Labels | 1,227 | 1,168 | 1,167 |
| Casts | 2,896 | 1,937 | 8,142 |
| Maximum brace depth | 12 | 12 | 13 |
| Lines at depth four or more | 5,934 | 6,330 | 10,058 |
| Lines over 120 characters | 247 | 440 | 9 |
| Code lines | 44,947 | 42,732 | 51,896 |

The 551 already-structured listings lost 660 locals and 585 single-use
locals. The 22 recovered listings introduced 1,258 named locals, of
which 235 are single-use. They account for 183 of the 193 additional
long lines. The UDA-specific count of visible unresolved expressions
rose from 258 to 558. This counts appearances of unknown entry values,
call clobbers, flag placeholders and indirect jumps, including repeated
uses. It does not count unique root causes or measure IDA accuracy.

### Remaining differences

Summing only positive differences at matched addresses, Ledger excess
gotos fell from 320 to 259 across 44 remaining functions. This misses
the target of fewer than 200. Twenty listings lost jumps and five gained
them. At 0x100004b9c the count fell from 163 to 139. At 0x100005ad0 it
rose from 71 to 78 after SSA reconstruction. The biggest remaining gap
is 0x100017a04 with 74 jumps versus 43. See the [address breakdown](quality/recover57-ledger-changes.csv).

Arity agreement remained 323 of 336 comparable signatures. The coarse
parameter class comparison remained 105 of 137 comparable positions.
The new object and return rules have targeted regression coverage.
The fixed sample provides no evidence of an aggregate type agreement gain.

| Matched sample | Single-use locals | Gotos | Positive excess |
|---|---:|---:|---:|
| [Mixed O2, 1,146](quality/recover57-O2.html) | 2,234 → 1,904 | 2,268 → 2,177 | 405 → 332 |
| [Mixed Os, 1,146](quality/recover57-Os.html) | 2,138 → 1,808 | 2,268 → 2,177 | 405 → 332 |

The mixed images overlap Ledger. All 2,899 static UDA records retained
their call addresses and targets. All printed jump destinations resolved
to unique labels. The original Ledger register listings retained the same
number of explicit indirect jumps. These checks cannot establish that
every recovered path is semantically equivalent.

### Verification

The [labelled suite](quality/recover57-independent.json) passed 331,776
checks and the [loop fixture](quality/recover57-loops.json) passed 189,440.
The graph harness compares 7,168 generated graphs on 32 inputs each.
[Generated families](quality/recover57-generated.json), [ARM64](quality/recover57-aarch64-apple-darwin.html)
and [x86-64](quality/recover57-x86_64-linux-android.html) provide separate
checks. On the ARM64 fixture the new partial SSA output for repeat_slot
added 13 single-use locals at each of O1, O2 and O3. Runtime was not
benchmarked.

## Private paths in switch cases

[Ledger side by side](quality/shared56-ledger.html) · [Changes by address](quality/shared56-ledger-changes.csv) · [Transfer counts](quality/shared56-transfers.json) · [Algorithm](decompiler.md)

| Matched sample | UDA gotos before → after | IDA gotos | Positive excess before → after |
|---|---:|---:|---:|
| [Ledger, 574](quality/shared56-ledger.json) | 2,217 → 2,165 | 2,195 | 372 → 320 |
| [Mixed O2, 1,146](quality/shared56-O2.html) | 2,316 → 2,268 | 2,771 | 453 → 405 |
| [Mixed Os, 1,146](quality/shared56-Os.html) | 2,316 → 2,268 | 2,963 | 453 → 405 |

Five Ledger functions lost jumps and none gained any. Two more lost
redundant case braces. Across matched listings the printer removed 52
gotos, 55 labels and 116 lines. It added 33 breaks. Continue and return
counts stayed constant. Single-pass blocks fell from 170 to 165. The
search moved more code inside switches, increasing the number of lines
at brace depth four or greater from 5,840 to 5,934.

| Ledger address | Before | After | IDA | Lines at depth four or greater before → after |
|---|---:|---:|---:|---:|
| 0x1000042b8 | 89 | 66 | 59 | 0 → 0 |
| 0x100004b9c | 177 | 163 | 130 | 22 → 31 |
| 0x100017a04 | 83 | 74 | 43 | 138 → 162 |
| 0x100028254 | 34 | 29 | 29 | 22 → 80 |
| 0x100005ad0 | 72 | 71 | 60 | 18 → 21 |

The samples overlap. In each mixed image one listing gained four gotos
while recovering an eight-case switch. Across all three runs the audit
found no changes in function headers, rendering modes, call addresses
or targets. Every printed jump resolved to a unique label. Ledger still
has [27 partial SSA functions](quality/shared56-ledger.csv) and 23
register listings across 585 UDA starts. The comparison excludes 11
UDA-only and 92 IDA-only addresses. Positive excess sums only the 49
matched Ledger functions where UDA prints more jumps. The largest
remaining difference is 36 jumps at 0x100031658. Fewer total gotos
cannot establish readability or correctness. Runtime was not measured.

### Checks

The compiled graph harness passed 229,376 comparisons on 7,168 graphs,
including 1,024 new switch graphs. The [labelled suite](quality/shared56-independent.json)
passed 331,776 checks and [reverse loops](quality/shared56-loops.json)
passed 189,440. See the [generated families](quality/shared56-generated.json),
[ARM64](quality/shared56-aarch64-apple-darwin.html) and
[x86-64](quality/shared56-x86_64-linux-android.html) comparisons.
These semantic checks use generated programs. Ledger checks compare
static listings and analysis metadata.

## Layout and expression recovery

[Ledger side by side](quality/read55-ledger.html) · [Changes by address](quality/read55-ledger-changes.csv) · [Raw transfers](quality/read55-transfers.json) · [Algorithm](decompiler.md)

| Sample | Listings changed | UDA gotos before → after | IDA gotos | Excess before → after |
|---|---:|---:|---:|---:|
| [Ledger, 574](quality/read55-ledger.json) | 233 | 2,254 → 2,217 | 2,195 | 390 → 372 |
| [Mixed O2, 1,146](quality/read55-O2.html) | 423 | 2,365 → 2,316 | 2,771 | 480 → 453 |
| [Mixed Os, 1,146](quality/read55-Os.html) | 423 | 2,365 → 2,316 | 2,963 | 480 → 453 |

The samples overlap. Excess sums only positive differences at matched
addresses. The Ledger net gap fell from 59 to 22, but 50 listings still
have extra jumps. The four largest differences account for 153 of those
372 jumps. In the other direction UDA emits 350 fewer jumps. Use the
**More gotos than IDA** and **Review tradeoffs** filters to inspect them.

| Matched Ledger measure | Before | After |
|---|---:|---:|
| Casts | 3,734 | 2,896 |
| Locals | 7,405 | 7,358 |
| Single-use locals | 1,758 | 1,723 |
| Lines at brace depth four or more | 6,114 | 5,840 |
| Lines reaching five nested parentheses | 537 | 503 |
| Lines over 120 characters | 257 | 247 |
| Single-pass blocks | 167 | 170 |
| Breaks | 1,149 | 1,153 |
| Continues | 215 | 197 |
| Compound updates | 0 | 928 |

The table uses lexical counts with comments and literals filtered.
Raw transfer counts include all lines. Twenty-six functions lost jumps
and three gained them. At 0x100022ac4, an eight-case switch returns at
the cost of four jumps. At 0x100009098 and 0x10002109c a single-pass
block disappeared for one additional jump each. At 0x100027d80 the
jump count fell from 29 to 20, matching IDA, but two single-pass blocks
added 18 deeply nested lines. At 0x100004b9c casts fell from 406 to 220
while the 177 jumps remained. Only one new for loop appeared on Ledger.

All 2,899 UDA records across the three images retained their headers,
rendering categories and call-site addresses and targets. All jump
destinations resolved uniquely. The 585 Ledger records still include
535 full SSA, [27 partial SSA](quality/read55-ledger.csv) and 23 register
listings. There were 92 IDA-only starts and 11 UDA-only starts.
Arity agreement stayed at 323 of 336 comparable signatures. The new
coarse type comparison found agreement at 105 of 137 classifiable
formal positions in both versions. These are selective peer comparisons.
They do not measure whole-program accuracy. Runtime was not measured.

### Validation

The [compiled rewrite tests](../crates/uda-analysis/src/structure/readable.rs)
compare before and after return values and predicate evaluation traces
for four patterns over 65,536 inputs each. The [graph tests](../crates/uda-analysis/src/structure/tests.rs)
compare 6,144 generated graphs on 32 inputs each. The
[reverse loop checker](quality/read55-loops.json) checked 740 held-out loops
on 256 inputs each. These checks execute generated fixtures only.

The [labelled suite](quality/read55-independent.json) covers 331,776 checks
in named and stripped builds. See the [O2](quality/read55-holdout-2.html)
and [Os](quality/read55-holdout-s.html) holdouts, [generated families](quality/read55-generated.json),
[ARM64](quality/read55-aarch64-apple-darwin.html) and
[x86-64](quality/read55-x86_64-linux-android.html) reports. These tests
cover selected semantics and cannot prove equivalence on the Ledger image.

## Loop exits and guard clauses

[Ledger side by side](quality/flow54-ledger.html) · [Changes by address](quality/flow54-ledger-changes.csv) · [Transfer and formatting counts](quality/flow54-transfers.json) · [Algorithm](decompiler.md)

| Matched functions | Previous UDA gotos | Current UDA gotos | IDA gotos | Functions with fewer gotos |
|---|---:|---:|---:|---:|
| [Ledger, 574](quality/flow54-ledger.json) | 2,504 | 2,254 | 2,195 | 64 |
| [Mixed O2, 1,146](quality/flow54-O2.html) | 2,726 | 2,365 | 2,771 | 162 |
| [Mixed Os, 1,146](quality/flow54-Os.html) | 2,726 | 2,365 | 2,963 | 162 |

Across the 574 shared Ledger starts, 282 listings changed and none
gained gotos. UDA removed 250 jumps, closing 81% of the previous net
difference. The remaining difference of 59 hides substantial variation.
Counting only functions where UDA has more gotos, the excess fell
from 551 to 390. In the other direction UDA now prints 331 fewer
gotos than IDA. The two mixed images overlap Ledger.

| Ledger listing measure | Previous | Current |
|---|---:|---:|
| Jump labels | 1,429 | 1,298 |
| Breaks | 953 | 1,149 |
| Continues | 266 | 215 |
| Single-pass blocks | 101 | 167 |
| Returns | 1,284 | 1,311 |
| Lines | 48,073 | 46,309 |
| Lines indented at least 24 spaces | 3,039 | 2,629 |
| Lines longer than 120 characters | 647 | 644 |
| Else-if joins | 0 | 118 |

Combining gotos, breaks and continues gives 105 fewer explicit transfers.
Including returns gives 78 fewer. These counts describe the printed
code. They cannot establish whether any given listing is clearer or
whether its recovered logic is correct.

### Examples worth inspecting

* At `0x100018058`, the new guards eliminate the only jump and reduce
  the listing from 33 lines to 22. One extra plain return allows two
  paths to finish independently.
* At `0x10000376c`, an else-if keeps a conditional call and its
  surrounding stores at a shallower indentation.
* At `0x10002ecdc`, 26 jumps became five. The new listing adds eight
  breaks and the number of deeply indented lines rises from 12 to 28.
  This is a useful counterexample when evaluating the layout score.

### Runtime

[Five alternating release runs](quality/flow54-time.json) after one
warm-up per build put the median Ledger diagnostics time at 3.607 seconds,
up from 2.648 seconds (36%). This measures the full image. Individual
function times can vary. Reusing equivalent layout plans preserved
byte-identical output for all 2,899 UDA records across the three images
compared with the same search without caching.

### Validation

The [graph harness](../crates/uda-analysis/src/structure/tests.rs)
compared compiled listings against a direct traversal for 6,144 generated
graphs and 32 inputs each. All 196,608 comparisons passed. The
[reverse traversal checks](quality/flow54-loops.json) passed 189,440
comparisons on 740 generated loops. The checker now expects the exact
one-line guard printed by UDA. Only generated fixtures are executed.

The [labelled runs](quality/flow54-independent.json) passed 331,776 input
checks across named and stripped builds. See the [O2](quality/flow54-holdout-2.html)
and [Os](quality/flow54-holdout-s.html) regressions, the [expanded
fixtures](quality/flow54-generated.json) and the [ARM64](quality/flow54-aarch64-apple-darwin.html)
and [x86-64](quality/flow54-x86_64-linux-android.html) comparisons.

Across Ledger and both mixed images the audit found no changes in
function headers, call-site addresses and targets, switch case counts
or rendering categories. Every goto resolved to a unique label.
The 585 UDA starts on Ledger still comprise 535 full SSA,
[27 partial SSA](quality/flow54-ledger.csv) and 23 register listings.
The comparison excludes 92 IDA-only and 11 UDA-only starts.

## Shared continuations and loop scope

[Ledger side by side](quality/joins53-ledger.html) · [Changes by address](quality/joins53-ledger-changes.csv) · [Transfer counts](quality/joins53-transfers.json) · [Algorithm](decompiler.md)

| Matched functions | Previous UDA gotos | Current UDA gotos | IDA gotos |
|---|---:|---:|---:|
| [Ledger, 574](quality/joins53-ledger.json) | 2,932 | 2,504 | 2,195 |
| [Mixed O2, 1,146](quality/joins53-O2.html) | 3,163 | 2,726 | 2,771 |
| [Mixed Os, 1,146](quality/joins53-Os.html) | 3,163 | 2,726 | 2,963 |

Across Ledger, 96 listings lost gotos and none gained any. The
428 removed jumps close 58% of the previous 737-jump difference.
At `0x100013a30`, UDA went from 57 gotos and 505 lines to 29 gotos
and 453 lines, with two single-pass blocks and 23 local breaks.
At `0x100022ac4`, layout selection traded an eight-case switch for
a conditional tree and saved four gotos. The switch can be easier
to follow. A smaller count alone cannot establish readability or
accuracy, especially on the two mixed images which overlap Ledger.

| Printed constructs on shared Ledger starts | Previous | Current |
|---|---:|---:|
| Jump labels | 1,657 | 1,429 |
| Breaks | 629 | 953 |
| Continues | 260 | 266 |
| Single-pass blocks | 17 | 101 |
| Returns | 1,247 | 1,284 |
| Lines | 48,426 | 48,073 |
| Characters | 1,755,948 | 1,784,056 |

Counting gotos, breaks and continues together gives 98 fewer
explicit transfers. The extra indentation increased the total text size.
The comparison uses the same IDA reference and excludes 92 IDA-only
and 11 UDA-only starts. All 585 UDA starts kept their original category
with 535 full SSA, [27 partial SSA](quality/joins53-ledger.csv) and
23 register listings. All three images retained identical headers and
call-site addresses and targets. Every jump resolved to a unique label.

The [release timing comparison](quality/joins53-time.json) used one warm-up
per binary and five alternating pairs of Ledger diagnostics runs. Median
wall time went from 2.976 to 3.051 seconds, a 2.5% increase. Individual
times overlap, so this is a local observation with limited precision.

### Checks

The native graph test compared 4,608 generated graphs with 32 inputs
each, including 1,536 new acyclic graphs with shared exits. All 147,456
results matched the interpreter. The [reverse traversal check](quality/joins53-loops.json)
covered 740 generated loops on 256 inputs each. These tests run generated
fixtures only. They do not establish equivalence for arbitrary binaries.

The [source-labelled fixtures](quality/joins53-independent.json) passed
331,776 input checks. The [expanded fixtures](quality/joins53-generated.json)
passed 128,000 return checks. The [ARM64](quality/joins53-aarch64-apple-darwin.html)
and [x86-64](quality/joins53-x86_64-linux-android.html) reports compare
the previous and new release builds with IDA across four builds per target.

## Loop restructuring and temporary elimination

[Ledger comparison](quality/latch52-ledger.html) · [Changes by address](quality/latch52-ledger-changes.csv) · [Source-labelled runs](quality/latch52-independent.json) · [How the transformations work](decompiler.md)

The previous build is the indexed-record pass. The large reductions
come from repeated traversal patterns in three families of generated
functions. The effect on Ledger was smaller.

| Listings | Previous locals | Current locals | IDA 9.4 locals | Previous single-use | Current single-use | IDA single-use |
|---|---:|---:|---:|---:|---:|---:|
| [Ledger, 574 shared starts](quality/latch52-ledger.json) | 7,420 | 7,405 | 6,964 | 1,775 | 1,760 | 1,210 |
| [Regression O2, 2,592 functions](quality/latch52-holdout-2.html) | 4,687 | 2,466 | 985 | 2,344 | 123 | 0 |
| [Regression Os, 2,592 functions](quality/latch52-holdout-s.html) | 3,332 | 2,344 | 740 | 988 | 0 | 0 |
| [ARM64 fixtures, four builds](quality/latch52-aarch64-apple-darwin.html) | 413 | 357 | 334 | 137 | 81 | 93 |
| [x86-64 fixtures, four builds](quality/latch52-x86_64-linux-android.html) | 379 | 367 | 382 | 124 | 112 | 116 |

Of the 25 changed Ledger listings, 13 lost at least one local and
none gained one. Across the 585 UDA starts, occurrences of
`while (true)` fell from 469 to 457 and `do` loops rose from 82 to 94.
The goto count stayed at 2,932 against IDA's 2,195 on shared starts.
The 535 full SSA functions, [27 partials](quality/latch52-ledger.csv)
and 23 register fallbacks stayed in their original categories.
The mixed [O2](quality/latch52-O2.html) and [Os](quality/latch52-Os.html)
images each lost 14 locals. Across the three images, call locations and
targets, function headers and rendering categories stayed stable. Every
printed goto resolved to a unique label.

The 740 remaining loops in the size-optimized reverse-walk family now
print a trailing condition. The other 124 variants had already lost the
loop during compilation. Across the two optimization levels, all 864
window variants folded the loaded pointer into the indexed expression.
The 7,776 development functions were unchanged at
[O2](quality/latch52-dev-2.json) and [Os](quality/latch52-dev-s.json).
The families are regression cases used in development. Local counts
measure the printed surface and cannot establish semantic equivalence.

### Checking the printed loops

The [Rust harness](../crates/uda-analysis/examples/independent.rs)
checks the emitted text against the exact permitted forms of the
generated reverse-walk fixture. It translates tuple initialization to
C++ tuple syntax and compiles only those validated listings in a temporary
directory. The input image is never executed. All 740 listings passed
256 comparisons each against a reverse traversal, for
[189,440 checks](quality/latch52-loops.json). This check is intentionally
specific to the current ARM64 fixture and compiler output. A new spelling
or optimization can require reviewing the allowed forms.

```sh
cargo build --locked --release -p uda-analysis --example independent
target/release/examples/independent target/loop-check holdout build
target/release/examples/independent target/loop-check holdout check-loops
```

Separately, the source-labelled benchmark passed 331,776 interpreted
SSA return checks. The two architecture suites checked 195,264 returns
and 86,784 compiled listing results. The
[expanded suite](quality/latch52-generated.json) checked 128,000 returns.

## Indexed records and loop-carried pointers

[Ledger side by side](quality/strides51-ledger.html) · [Changed functions](quality/strides51-ledger-changes.csv) · [Raw source-labelled runs](quality/strides51-independent.json) · [Recovery rules](decompiler.md)

This pass targets the three families previously called the holdout. Their
failures informed the changes, so they are now **regression cases**. The
following counts compare identical stripped ARM64 images and the same
IDA 9.4 exports. The named builds gave the same UDA counts.

| Source-labelled cases | Previous UDA | Current UDA | IDA |
|---|---:|---:|---:|
| [First parameter recognized as a pointer, O2](quality/strides51-holdout-2.html) | 1,728 / 2,592 | 2,592 / 2,592 | 988 / 2,592 |
| [First parameter recognized as a pointer, Os](quality/strides51-holdout-s.html) | 988 / 2,592 | 2,592 / 2,592 | 988 / 2,592 |
| Indexed record layouts, each build | 0 / 864 | 864 / 864 | Unscored |
| Local declarations, Os | 4,072 | 3,332 | 740 |
| Single-use locals, Os | 1,728 | 988 | 0 |

The record check requires a 32-byte stride, both expected field offsets,
64-bit reads and no writes. The previous UDA produced no records for
that family. The IDA column counts explicit pointer syntax in exported
prototypes and does not measure address arithmetic. Every function takes
a pointer first and a scalar second. Neither tool labeled the second
argument as a pointer. No general accuracy percentage follows from this
small set of repeated patterns.

All 740 size-optimized reverse loops previously missing the base now
use an indexed read. The other 124 variants had no loop left. O2 already
recognized the reverse-walk pointers. The 7,776 development listings
were unchanged at [O2](quality/strides51-dev-2.json) and
[Os](quality/strides51-dev-s.json). Across all eight runs, 331,776
interpreted SSA return checks passed with no skips. The
[benchmark](../crates/uda-analysis/examples/independent.rs) adds
`exact_bucket_layout` for the bucket row. Use the reproduction steps
below with a previous executable built before this change.

The [additional C fixture](../crates/uda-analysis/tests/fixtures/strides.c)
covers 16-byte entries, a running sum stored into the second field, and a
reverse traversal. The [tests](../crates/uda-analysis/tests/flow/objects.rs)
interpret both optimization levels for 128 inputs per function, comparing
all 768 returns and full synthetic memory maps. Further assembly tests
cover 24-byte strides, forward and backward walks, skipped updates,
pointer escapes, overlapping fields and implicit width changes. These
checks cover the underlying SSA. Separate assertions check printed forms.

### Larger images

Ledger changed 73 of 574 shared listings, including seven headers. Local
declarations went from 7,443 to 7,420 and single-use locals from 1,793
to 1,775. The goto total stayed at 2,932. One function gained a local
(`0x100009098`, 77 to 78) and another gained two gotos
(`0x100022ac4`, 11 to 13). UDA still has 535 full SSA functions,
[27 partials](quality/strides51-ledger.csv) and 23 register fallbacks.
Arity agreement stayed at 323 of 336 comparable signatures. IDA emitted
6,964 locals and 2,195 gotos on shared starts.

The mixed builds ([O2](quality/strides51-O2.html), [Os](quality/strides51-Os.html))
each lost 22 locals and two gotos. Function starts, rendering categories,
call addresses and targets stayed stable across all three images.
The [ARM64](quality/strides51-aarch64-apple-darwin.json) and
[x86-64](quality/strides51-x86_64-linux-android.json) suites checked
195,264 returns and the [expanded suite](quality/strides51-generated.json)
checked another 128,000.

## Pointer recovery on a separate C, C++ and Rust corpus

[Source and oracle](../crates/uda-analysis/examples/independent.rs) · [Raw measurements](quality/typed-independent.json) · [Parameter views](decompiler.md) · [Ledger comparison](quality/typed-ledger.html)

The corpus has 10,368 generated functions across **12 families of 864
variants**. Nine families were used during development. The other three
were built and scored after freezing the inference changes. They share
the same two-argument calling convention, compiler toolchain and generators.
The results measure a few access patterns repeatedly and cannot establish
general decompiler parity.

The table counts first arguments identified as pointers. Every first
argument is a pointer in source. UDA uses SSA types and IDA 9.4 uses
explicit stars in the first parameter of the exported definition. Integer
addresses in pseudocode receive no credit. IDA can still express the
correct computation using an integer address. No tool classified the
scalar second parameter as a pointer. This is a limited negative control.

| Stripped ARM64 sample | Functions | Previous UDA | Current UDA | IDA |
|---|---:|---:|---:|---:|
| [Development O2](quality/typed-dev-2.html) | 7,776 | 6,788 | 7,776 | 3,024 |
| [Development Os](quality/typed-dev-s.html) | 7,776 | 6,788 | 7,776 | 3,024 |
| [Holdout O2](quality/typed-holdout-2.html) | 2,592 | 1,728 | 1,728 | 988 |
| [Holdout Os](quality/typed-holdout-s.html) | 2,592 | 988 | 988 | 988 |

* The development gains cover 864 selected offsets and 124 masked
  offsets. Separately, all 2,592 double-pointer parameters now print
  two levels, up from zero. IDA printed two levels for 648. Named UDA
  builds gave the same counts. All tools recovered arity two throughout.
* Neither optimization improved on the holdout. UDA missed all 864
  indexed record bases at both settings and 740 reverse-loop bases at
  Os. On O2 holdout UDA emitted 4,687 locals against IDA's 985. The
  corresponding Os counts were 4,072 and 740. Both emitted zero gotos.
* Exact second-argument signedness remained at 1,728 development and
  864 holdout matches per build. No parameter received a named record
  layout on these fixtures. Recovering a pointer does not prove which
  class, structure or element type the source used.
* UDA produced full SSA for each entry. Eight inputs per function over
  two optimization levels and two symbol settings gave 331,776 passing
  return checks per version with zero skipped or unsupported cases.
  These compare interpreted SSA against a separate Rust calculation.
  They do not execute the target or validate the rendered text or IDA.

On [Ledger](quality/typed-ledger.json), 142 listings changed and 25
headers changed. Full SSA stayed at 535, partial SSA at 27 and register
fallbacks at 23. Of 574 shared starts, 323 of 336 comparable signatures
agreed in arity. UDA still emitted 2,932 gotos against IDA's 2,195.
Direct call locations and targets, rendering categories and jump-label
integrity were checked across Ledger and both mixed builds
([O2](quality/typed-O2.html), [Os](quality/typed-Os.html)).
The [ARM64](quality/typed-aarch64-apple-darwin.json) and
[x86-64](quality/typed-x86_64-linux-android.json) suites checked
195,264 returns combined. The [expanded suite](quality/typed-generated.json)
checked another 128,000.

The [paired Ledger timings](quality/typed-time.json) overlapped compilation
and varied substantially. Treat them as diagnostic data only.

### Reproduce the source-labelled comparison

Use an ARM64 Mac with Clang, Rust, the macOS SDK and an IDA installation
with the ARM64 decompiler for the reference step. Run from the repo root.
Keep a frozen copy of the previous build's `independent` executable for
the before column. Both executables must use the same fixture definitions.
Run the holdout only after freezing the change being evaluated.

```sh
cargo build --release --locked -p uda-analysis --example independent --example compare_image
e=target/release/examples
root=target/type-check
split=dev  # repeat with holdout
"$e/independent" "$root" "$split" build
"$BEFORE" "$root" "$split" measure > "$root/$split/previous.jsonl"
for opt in 2 s; do
    dir="$root/$split/$opt"
    cp "$dir/snapshot.jsonl" "$dir/baseline.jsonl"
    (cd "$dir" && "$IDAT" -A -Ohexrays:-nosave:reference.c:ALL sample)
done
"$e/independent" "$root" "$split" measure > "$root/$split/current.jsonl"
"$e/independent" "$root" "$split" reference > "$root/$split/ida.jsonl"
for opt in 2 s; do
    dir="$root/$split/$opt"
    "$e/compare_image" "$dir/sample" "$dir/reference.c" "$dir/baseline.jsonl" "$dir/report"
done
```

Set `BEFORE` and `IDAT` to absolute executable paths. For a standalone
run, omit the previous run, copy, IDA and comparison steps. Use a fresh
root for each build to avoid reusing an IDA database. The named binary
provides the function addresses. The stripped session must have no symbol
at each measured entry. Every run reports the image SHA-256. The timer
includes session creation and decompilation, plus snapshot formatting on
stripped builds. It excludes compilation and interpreted checks. These
single runs include concurrent build activity and cannot establish a speedup.

## Control flow and memory-aware expressions

[Ledger comparison](quality/regions-ledger.html) · [Per-function changes](quality/regions-ledger-changes.csv) · [Remaining partials](quality/regions-ledger.csv) · [Implementation](decompiler.md)

The prior release and this build used the same binaries and IDA 9.4
exports. All columns use the corrected counter, which ignores quoted
text and resumes counting after an inline comment. This changes the
previous Ledger single-use count from 3,116 to 3,117.

| Ledger, 574 matched functions | Previous UDA | Current UDA | IDA | UDA goal |
| --- | ---: | ---: | ---: | ---: |
| Gotos | 3,557 | 2,932 | 2,195 | <2,700 |
| Locals | 8,768 | 7,443 | 6,964 | <7,500 |
| Single-use locals | 3,117 | 1,793 | 1,210 | <1,800 |
| Casts | 3,758 | 3,734 | 8,142 | — |

196 matched functions use fewer locals and 118 use fewer gotos. None
increased on either measure. The comparison at `0x100022ac4` now shows
an eight-case switch. All 585 Ledger entries retained their rendering
category, with 535 full SSA, 27 partial SSA and 23 register listings.
Arity agreement remained at 323 of 336 comparable signatures. All
three images retained the same function addresses, headers, call
sites and direct targets. These are checks on the output and coverage.
They do not establish semantic equivalence on the full images.

| Mixed builds, 1,146 matches each | Locals before → now | Single-use before → now | Gotos before → now | IDA gotos |
| --- | ---: | ---: | ---: | ---: |
| [O2](quality/regions-O2.html) | 10,722 → 9,452 | 3,571 → 2,301 | 3,791 → 3,165 | 2,771 |
| [Os](quality/regions-Os.html) | 10,722 → 9,452 | 3,475 → 2,205 | 3,791 → 3,165 | 2,963 |

The mixed builds share source. The [ARM64](quality/regions-aarch64-apple-darwin.html)
and [x86-64](quality/regions-x86_64-linux-android.html) fixture runs checked
195,264 SSA returns and 86,784 executions of printed listings. The
[generated ARM64 suite](quality/regions-generated.json) checked 128,000
returns. The structure regression suite compared 3,072 generated graphs
with their compiled listings for 32 initial states each. A loop test now
checks that cancellation skips normal completion and reaches the shared
return once, since the layout no longer needs a label on the cancel path.

The [Ledger diagnostics timing](quality/regions-time.json) increased
from 1.9994 s to 2.2537 s (+12.7%) on this Mac. Each executable had
one warmup followed by five alternating pairs. This measures the full
CLI scan, including process startup. Interactive latency was not measured.

## Register lifetimes, structured exits and expression recovery

The baseline is the C++ inheritance and callback pass below. Each row
uses the same binary and IDA 9.4 export as its baseline. The two mixed
builds share source code. Counts of locals and jumps measure the
listings on matched addresses only. They cannot establish equivalence.

| ARM64 side by side | Matched | UDA locals before → now | IDA locals | UDA gotos before → now | IDA gotos | Changes |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| [Ledger](quality/source-ledger.html) | 574 | 9,020 → 8,768 | 6,964 | 3,597 → 3,557 | 2,195 | [CSV](quality/source-ledger-changes.csv) |
| [Mixed O2](quality/source-O2.html) | 1,146 | 11,176 → 10,722 | 8,203 | 3,829 → 3,791 | 2,771 | [CSV](quality/source-O2-changes.csv) |
| [Mixed Os](quality/source-Os.html) | 1,146 | 11,176 → 10,722 | 7,917 | 3,829 → 3,791 | 2,963 | [CSV](quality/source-Os-changes.csv) |

Across all 585 Ledger functions, 535 still have full SSA. Nine register
listings now have partial SSA with an explicit unresolved jump. This
takes register listings from 32 to 23 and partial listings from 18 to 27.
All 18 earlier partials remain open. [The inventory](quality/source-ledger.csv)
separates the new jump cases from stack, entry and call uncertainties.
Each mixed build has 944 full, 190 partial and 23 register listings.

On Ledger, 83 matched functions have fewer locals and 10 have more.
27 have fewer jumps and two have more (`0x100010ffc`, `0x100031658`).
Single-use locals increased from 3,113 to 3,116. Arity agreement stayed
at 323 of 336 comparable signatures. Two functions gained a 32-bit
return width, `0x100018058` and `0x1000180ec`. The address sets, call
sites and direct targets stayed fixed in all three comparisons.

### Expanded checks

[ARM64 macOS](quality/source-aarch64-apple-darwin.html) ·
[x86-64 Android](quality/source-x86_64-linux-android.html) ·
[Generated ARM64 results](quality/source-generated.json) ·
[Ledger CLI timings](quality/source-time.json)

Corpus 8 adds `guarded_join` and `carried_pair`. The direct comparisons
cover 60 bodies per optimization level on each architecture, including
six callback cases. At O0 through O3 the harness checks 195,264 SSA
returns and 86,784 executions of a subset of printed listings across
the two targets. The larger generated suite adds two families and two
input pairs. It checks 128,000 returns across 1,600 functions, four
optimization levels and two symbol settings. The independent graph test
compares compiled listings with graph traversal for 3,072 generated
graphs and 32 starting values per graph. These checks exercise fixtures.
They do not validate every path in Ledger.

Across the four optimization levels, ARM64 shows 426 locals in both
UDA builds and 334 in IDA. The x86-64 total fell from 388 to 385, with
382 in IDA. The x86-64 pointer parameter counts still differ substantially
(8 in UDA and 30 in IDA). Counts describe what each printer displays.
The known-source harness checks inputs and behavior separately.

On this Mac, the Ledger CLI diagnostics scan took 2.304 s before
and 2.318 s after (median of five alternating runs per build following
one warmup each). Both builds reported 82 incomplete graphs. Graph
coverage and the SSA rendering category are separate measurements.
This timing includes process startup and diagnostics, and covers UDA only.

## C++ inheritance and Ledger callback recovery

[Ledger side by side](quality/bases-ledger.html) · [Original 25 functions and remaining issues](quality/bases-ledger.csv) · [Mixed O2](quality/bases-O2.html) · [Mixed Os](quality/bases-Os.html)

| ARM64 image | UDA functions | IDA matches | Full SSA before → now | Partial SSA before → now | Register listings |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Ledger](quality/bases-ledger.json) | 585 | 574 | 528 → 535 | 25 → 18 | 32 |
| [Mixed O2](quality/bases-O2.json) | 1,157 | 1,146 | 942 → 944 | 183 → 181 | 32 |
| [Mixed Os](quality/bases-Os.json) | 1,157 | 1,146 | 942 → 944 | 183 → 181 | 32 |

The previous masked switch pass supplies the baseline. The reports use
the same IDA 9.4 exports. The three images retained the same function
addresses, call sites and direct targets. The mixed builds share code
and should be treated as two builds of one workload.

| Ledger function | Evidence used |
| --- | --- |
| `0x100017a04` | The local copy arms all use the same source and destination registers. |
| `0x100022fbc` | A caller supplies the table and another owner independently establishes a five-register argument prefix. |
| `0x100023178` | Two observed method implementations agree on a receiver and a two-register result. |
| `0x10002abd0` | An adapter unpacks the callback and its arguments before the owner frees the record. |
| `0x10002e9ec` | A direct global load reaches a table observed through a setter. |
| `0x100033330` | The null-selected default supports the two arguments loaded together. |
| `0x1000334bc` | The observed implementations support a receiver and stack context. The extra register is stale on some paths. |

All seven incomplete calls in Ledger's original partial group now have
inferred arguments. Indirect destinations can still be unknown. The
remaining 18 partial listings include eight with unavailable register
values after calls, seven with unproven entry registers, seven with
explicit frames, three with unspecified inputs or results and one with
unresolved flags. These groups overlap. Three split frames now use a
separate name for the stack pointer, preserving their saved registers.

The 574 matched Ledger listings have 3,597 gotos and 9,020 locals.
IDA has 2,195 and 6,964 respectively. Parameter counts agree in 321 of
334 comparable signatures. Full SSA measures the renderer's coverage.
It cannot establish source equivalence or the exact runtime target set.

Inheritance has a separate [compiled fixture](../crates/uda-analysis/tests/fixtures/inheritance.cpp).
It checks ordinary, non-public, repeated and virtual bases, the shared
base in a diamond, subobject offsets, secondary tables and class
annotations. The tests cover classic bindings, chained fixups, stripped
symbols and a build with RTTI disabled. See the [supported layouts and
limitations](decompiler.md#c-inheritance-and-object-layout).

## Masked switches and virtual calls

| Stripped ARM64 benchmark | Matched | Changed | UDA gotos before → now | IDA gotos | Changes |
| --- | ---: | ---: | ---: | ---: | --- |
| [Mixed O2](quality/dispatch-O2.html) | 1,146 | 96 | 4,597 → 3,829 | 2,771 | [CSV](quality/dispatch-O2.csv) |
| [Mixed Os](quality/dispatch-Os.html) | 1,146 | 96 | 4,597 → 3,829 | 2,963 | [CSV](quality/dispatch-Os.csv) |
| [Ledger totals](quality/dispatch-ledger.json) | 574 | 0 | 3,604 → 3,604 | 2,195 | Unchanged |

The baseline is the cross-block lifetime pass below. The reports use
the same IDA 9.4 exports. Both mixed builds contain the same 96 variations
of the C++ `visit` function in the [mixed generator](../crates/uda-analysis/examples/mixed.rs).
At O2 address `0x10003b23c`, eight switch values share five bodies.
Cases 1 and 5 skip the final increment. One explicit jump preserves that
path. Both virtual calls retain their original addresses and indirect
operands. Their shared slot now supplies an inferred 64-bit result.

Across all 1,157 UDA listings in each mixed build, unknown return types
fell from 282 to 186. The matched listings lost 192 local declarations
and gained 96 single-use locals. No function gained jumps. All three
images retained their addresses, call targets and rendering categories.
Ledger still has 25 partial SSA listings and each mixed image has 183.

A separate check compiled the 192 changed listings as C with definitions
for UDA scalar types and a substitute receiver implementing the fixture's
virtual method. For each listing, 256 inputs covered all eight selector
values, high bits and unsigned wraparound. All 49,152 comparisons matched
the reference return value, call count and ordered callback arguments.
This checks the generated control flow with a known receiver. It does
not exercise the original binary's loader or prove the observed targets
are exhaustive.

## Cross-block lifetimes, branch layout and pointer parameters

| Stripped ARM64 benchmark | Matched | Locals before → now | IDA locals | Gotos before → now | IDA gotos | Per-function changes |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| [Ledger](quality/global-ledger.html) | 574 | 11,119 → 9,032 | 6,964 | 3,841 → 3,604 | 2,195 | [CSV](quality/global-ledger.csv) |
| [Mixed O2](quality/global-O2.html) | 1,146 | 13,451 → 11,370 | 8,203 | 4,841 → 4,597 | 2,771 | [CSV](quality/global-O2.csv) |
| [Mixed Os](quality/global-Os.html) | 1,146 | 13,451 → 11,370 | 7,917 | 4,841 → 4,597 | 2,963 | [CSV](quality/global-Os.csv) |

These comparisons use the previous Ledger review as the UDA baseline and
the same IDA 9.4 exports. Counts cover matched addresses only. The two
mixed builds share source and runtime code with the other benchmarks.

On Ledger, 184 functions use fewer local declarations and none use more.
Single-use locals fell from 3,387 to 3,115. At 0x100011448, declarations
fell from 485 to 291 and gotos from 179 to 162. This function remains
partial. In all, 68 functions have fewer gotos. Two gained one each,
0x10000cfd0 and 0x1000147d8. The new listings use 13 and two fewer
locals respectively. Variable reuse can change which edges need explicit
assignments, even when the layout pass chooses its cheapest candidate.

Each image gained ten inferred pointer parameters among matched listings.
Inspect 0x100003da8 in Ledger for a one-word argument now shown as a
pointer. The inferred access width describes memory use. It does not
establish the source type. IDA sometimes prints an integer for the same
argument. Agreement on parameter counts stayed at 321/334 for Ledger
and 799/821 for each mixed image among comparable closed signatures.
The full-image counts stayed at 528 full SSA, 25 partial SSA and 32
register listings on Ledger and 942, 183 and 32 respectively on each
mixed image.

All three images retained the same function addresses, call sites and
targets. The generated fixtures passed 86,784 compiled listing checks
and 269,952 SSA return checks, including the expanded corpus. The linked
images were compared statically. The counts measure the shape of the
output and cannot establish behavioral equivalence.

## Ledger partial function review

[Three changed listings alongside IDA](quality/ledger-28.html) · [All 28 functions and remaining issues](quality/ledger-28.csv) · [Comparison totals](quality/ledger-28.json)

The stripped ARM64 Ledger image went from 525 to 528 full SSA listings,
28 to 25 partial SSA listings and stayed at 32 register listings. All
585 addresses and call targets were retained. Of the 574 functions in
the saved IDA 9.4 export that matched UDA, only three listings changed.

| Function | Change | Remaining uncertainty |
| --- | --- | --- |
| 0x100008b6c | Recovered 752 bytes of local storage and removed 12 register saves | The indexed storage still uses a byte array |
| 0x100009678 | Recovered the same layout with a different element stride | The element types are still incomplete |
| 0x10002a074 | Recovered a forwarded pointer and length across a receiver adapter | The callback type and return type are inferred only partially |

The three function parameter counts agree with IDA. For 0x10002a074,
IDA shows one argument at the outgoing tail call. UDA shows three
because the caller builds a byte slice, the wrapper preserves both
registers, and independent callers of the adapter supply three arguments.
The listing labels the inference. The concrete method remains unknown.
The common closed-signature comparison stayed at 320/333 and excludes
the newly closed wrapper.

Both mixed builds went from 185 partial listings to 183. The same two
loop variants account for each gain. No previously full SSA listing
regressed across these three images. The comparison is static. The
separate generated tests exercise register copies, overlapping writes,
conflicting callers and invalid depth updates.

The comparison example now writes `partials.csv` for the union of the
previous and current partial sets, including addresses outside the IDA
intersection. The counts overlap. Of the 25 remaining Ledger cases,
ten have unavailable register values after calls, nine have explicit
frames, seven have unproven entry values, seven have incomplete calls,
three have unspecified results or inputs and one has unresolved flags.

## Expression and wrapper recovery

[Ledger](quality/expressions-28.html) · [Mixed O2](quality/expressions-O2.html) · [Mixed Os](quality/expressions-Os.html)

These reports compare the previous register and branch pass with the new
printer and dispatch analysis, using the same stripped ARM64 images and
IDA 9.4 exports. Counts of single-use locals cover matched listings.
Partial counts include all UDA functions, including unmatched addresses.

| Image | Matched | Single-use locals before | Now | IDA | Partial SSA before | Now |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Ledger | 574 | 3,974 | 3,389 | 1,210 | 28 | 28 |
| Mixed O2 | 1,146 | 4,525 | 3,841 | 1,591 | 281 | 185 |
| Mixed Os | 1,146 | 4,429 | 3,745 | 1,401 | 281 | 185 |

In each mixed build, 122 calls previously marked with forwarding uncertainty
now have a closed one-register argument list. All 122 kept the same
observed x0 argument. The symbol-bearing images identify 96 destinations
as the one-argument C++ apply functions. The other 26 destinations are
two-call wrappers that first invoke one of those functions and match the
one-argument Rust fold pattern. The same 96 wrapper variants
account for the improvement in full SSA coverage at both optimization levels.
At 0x100001200 in O2, inspect the first call and the masked return value.
The total number of register listings stayed at 32 in each image. On the
common set of closed signatures, agreement with IDA stayed at 320/333 on
Ledger and 702/724 on each mixed build. Those figures exclude newly closed
signatures. None of the three comparisons lost or gained call sites.

The fixed two-architecture corpus passed 86,784 compiled listing checks
and 188,032 SSA return checks across four optimization levels. The separate
generated corpus passed 81,920 return checks. These execution checks cover
generated fixtures only. The linked-image comparison measures printed
structure and cannot establish semantic equivalence to IDA.

## Register lifetimes, branch trees and virtual tails

[Ledger comparison](quality/registers-30.html) · [All 30 partial functions](quality/registers-30.csv) · [Mixed O2](quality/mixed-O2.html) · [Mixed Os](quality/mixed-Os.html)

| Stripped ARM64 image | Matched listings | Previous gotos | Current gotos | IDA 9.4 gotos | Parameter counts matching IDA |
| --- | ---: | ---: | ---: | ---: | ---: |
| Ledger | 574 | 4,329 | 3,870 | 2,195 | 320/333 |
| Mixed, optimized for speed | 1,146 | 5,440 | 4,872 | 2,771 | 702/724 |
| Mixed, optimized for size | 1,146 | 5,440 | 4,872 | 2,963 | 702/724 |

The same parameter counts agreed before and after. The comparison excludes
open signatures and functions rendered as registers by either UDA version.
The ledger used its existing export. Both mixed images received fresh IDA
exports. The two builds share generated sources and linked runtime code.

Across 585 ledger functions, full SSA rose from 523 to 525, partial SSA
fell from 30 to 28 and 32 remained register listings. The original 30 had
85 distinct unavailable register and call-address pairs, counted within
each function. They now have 67. Unproven entry registers fell from 14
to 12. Inspect 0x100022ac4 and 0x10002615c for the two recovered functions.
At 0x100017a04 the second results are visible but an indirect branch in
the tail callee still prevents a complete argument list.

138 ledger listings lost jumps and none gained any. Printed locals rose
from 11,700 to 11,718. Jumps to synthetic edge labels rose from 113 to
158 even as total jumps fell. All 635 numeric case labels remain. A
separate execution test compares 3,072 generated graphs with 32 initial
states each against compiled control-flow listings.

### Mixed workload

The Rust generator builds a driver with optional results, C functions
with nested loops and paired returns, and C++ methods with virtual calls
and switch arms. Run on an ARM64 Mac with Clang and Rust installed.

```sh
cargo run --release --locked -p uda-analysis --example mixed -- target/mixed
```

Each of the O2 and Os directories contains the source files, a binary
with local symbols removed and a further stripped copy under
`stripped/sample`. Use the linked comparison instructions below on each
identical image before and after changing UDA. Generated programs are
analyzed statically.

In each stripped build, 96 register listings moved to SSA and one partial
function moved to SSA. Of 1,157 UDA functions, 844 now render as SSA,
281 as partial SSA and 32 as registers. Each build lost jumps in 237
functions and gained none. Printed locals rose from 13,553 to 14,147.
Both versions with external symbols retained also recovered 96 virtual
tails. These cases repeat one source pattern with different constants.
The two optimization levels use different receiver lifetimes. Search for
0x10003b23c in O2 or 0x100036748 in Os to inspect a dispatch. Both call
addresses remain dynamic. Correct argument counts on these examples do
not establish general C++ type or target recovery.

## Forward guards and closure arguments

[Compare 574 functions](quality/flow-33.html) · [Summary](quality/flow-33.json) · [Review all 33 partial functions](quality/partial-33.csv)

The same stripped ARM64 ledger executable and saved IDA 9.4 export give
the following results. Library code accounts for much of this sample.

| Measure | Previous UDA | Current UDA | IDA |
| --- | ---: | ---: | ---: |
| Explicit gotos | 4,662 | 4,329 | 2,195 |
| Jumps to UDA edge labels | 163 | 113 | — |
| Parameter counts matching IDA | 320/333 | 320/333 | — |
| Printed locals | 11,706 | 11,700 | 6,964 |

127 matched functions lost jumps and none gained any. All 635 numeric
case labels remain. The report changed in 148 functions. The label audit
checked that every printed jump has a unique destination. The separate
path test runs compiled listings for 1,536 generated graphs with 32 seeds
each against their original edges.

Across all 585 UDA functions, 523 now render as SSA, 30 as partial SSA
and 32 as register listings. Three sites gained inferred argument lists
from one closure and its two adapters. The callback still has a dynamic
destination. These classifications describe recovery in UDA and cannot
establish source equivalence.

The remaining groups overlap. Fourteen functions use values unavailable
after calls, nine use unproven entry registers, eleven retain explicit
frames and eight have open calls. Five have only an explicit frame left.
Their split allocations now share a sized byte array. Indexed accesses
could reach the save area, so the listings retain the memory operations.

## Nested loops, shared switches and recursive inputs

[Compare the 574 functions](quality/nested-loops.html) · [Summary](quality/nested-loops.json) · [Signature review](quality/recursive-17.csv)

The comparison reuses the previous stripped ARM64 ledger image and IDA 9.4 export.
It includes linked library code and uses the same 333 comparable signatures.

| Measure | Previous UDA | Current UDA | IDA |
| --- | ---: | ---: | ---: |
| Explicit gotos | 5,520 | 4,662 | 2,195 |
| Parameter-count disagreements with IDA | 17 | 13 | 0 |
| Printed while clauses | 528 | 535 | 603 |

149 functions lost jumps and none gained any. The largest reduction came
from moving small, single-entry blocks into branches. Jumps to synthetic
edge labels fell from 708 to 163. All 635 numeric case labels remain.
Cases that immediately jump to another label fell from 161 to 77.
The report changed in 154 functions. Printed syntax counts measure the
shape of the output and do not prove behavioral equivalence.

Two recursive bodies (0x10000cfd0 and 0x10000d4e0) and two wrappers
(0x1000066a0 and 0x100006848) account for all four signature changes.
Six calls lost a forwarded argument, including both upstream calls from
0x100016c28. All 2,408 call addresses, targets and partial flags stayed
stable. The 585 UDA bodies remain at 520 full SSA, 33 partial and
32 register listings, with 50 open calls.

The differential test exercises 768 generated graphs on 32 inputs each,
with a 40-step bound. Dedicated fixtures cover nested dispatch, externally
entered switch tails, overlapping spills, derived addresses, incoming
stack reads, and callees that consume stack words. The source-backed
[ARM64](quality/aarch64-apple-darwin-nested-loops.json) and
[x86-64](quality/x86_64-linux-android-nested-loops.json) runs cover
464 listings at four optimization levels.

## Control flow and signature audit

[Search 574 matched functions](quality/control-flow.html) · [Review all 34 signatures](quality/signatures-34.csv) · [Summary](quality/control-flow.json)

Same stripped ARM64 Rust ledger executable and IDA 9.4 export as the previous run.
The input includes runtime and library code. Each row matches by start address.
The comparison uses the same 333 comparable signatures and 574 matched bodies.

| Measure | Previous UDA | Current UDA | IDA |
| --- | ---: | ---: | ---: |
| Explicit gotos | 6,620 | 5,520 | 2,195 |
| Parameter counts matching IDA | 299 | 316 | 333 |
| Locals | 11,710 | 11,708 | 6,964 |
| Single-use locals | 3,996 | 3,993 | 1,210 |

124 functions lost jumps and none gained any. Grouping identical switch
destinations accounts for 474 of the 1,100 removed gotos. All 635 case
labels remain. The other 626 come from restructuring loops and choosing
fallthrough paths. The number of printed while clauses rose from 235 to 528.
Every explicit transfer in the matched UDA listings has a destination label.

13 agreements follow from retaining gaps in the integer register sequence.
An unobserved slot keeps an unknown type. The count of printed unknown
tokens rose from 370 to 400, including these placeholders. Three further
agreements come from recovering register outputs and one from retaining
observed inputs at the process entry. The 17 remaining disagreements include
recursive forwarding, nonstandard helper interfaces and disputed stack
arguments. Agreement does not establish the original source signature.

All 585 UDA bodies retained their prior rendering mode (520 full SSA,
33 partial, 32 register listings). The 2,408 call addresses, targets and
partial flags stayed stable, including 50 open calls.

The generated graph test compares 384 compiled listings on 32 inputs each
against a graph interpreter with a 40-step bound. The separate source-backed
runs on [ARM64](quality/aarch64-apple-darwin-control-flow.json) and
[x86-64](quality/x86_64-linux-android-control-flow.json) passed 188,032
return checks, 21,696 memory checks and 86,784 printed listing checks.
The additional generated ARM64 run matched the previous 81,920 return checks.

## Expressions and type recovery

[Compare 574 functions](quality/ledger-ida.html) · [Summary](quality/ledger-ida.json) · [ARM64 fixtures](quality/aarch64-apple-darwin-parity.html) · [x86-64 fixtures](quality/x86_64-linux-android-parity.html)

This run compares a stripped ARM64 build of the Rust ledger example including linked
runtime and library code. IDA Professional 9.4 produced 666 parseable bodies.
Matching by start address left 92 IDA-only and 11 UDA-only bodies. The same
start does not guarantee identical boundaries. Counts below cover the intersection.

| Listing metric | Previous UDA | Current UDA | IDA |
| --- | ---: | ---: | ---: |
| Locals | 12,029 | 11,710 | 6,964 |
| Single-use locals | 4,332 | 3,996 | 1,210 |
| Casts | 3,768 | 3,764 | 8,142 |
| Gotos | 6,619 | 6,620 | 2,195 |
| Indirect calls in text | 172 | 172 | 91 |

187 listings changed. 129 have fewer locals and five have more.
At `0x1000309ec` an edge now copies a merged value and jumps to the shared
continuation. Review this extra jump when improving control flow.
Both UDA versions agree with IDA on parameter count for 299 of 333
comparable signatures. The comparison skips register listings, ellipses,
marked X8 outputs and unparseable signatures. Counts estimate surface
features and cannot establish correctness or an overall parity percentage.

Across all 585 UDA bodies the breakdown remains 520 full SSA, 33 partial
and 32 register listings. All 2,408 call records agree with the prior snapshot,
including 50 open calls. One input qualified for possible enum tags.

The 464 source-backed listings across two architectures and four optimization
levels passed 188,032 return checks, 21,696 memory checks and 86,784 printed
listing checks. Single-use locals fell from 319 to 265. IDA printed 201.
The separate generated ARM64 suite reproduced all 81,920 return checks.
Repeated configurations and generated variants are not independent programs.

### Repeating the linked comparison

Use a Hex-Rays C export with function address delimiters and the same image
base as UDA. Save a snapshot before changing the analysis library.

```sh
cargo run --release --locked -p uda-analysis --example compare_image -- sample reference.c - before
cargo run --release --locked -p uda-analysis --example compare_image -- sample reference.c before/current.jsonl after
```

Open `after/compare.html` locally. It embeds all three listings.
New snapshots include the image SHA-256. Older JSONL snapshots without
hashes require independent verification of the image and address set.

## Register lifetimes and frame reuse

The [28-function audit](quality/lifetimes-28.csv) follows the 16 partial
bodies without open calls or explicit frames and the 12 with a frame
and no open call. Three in each group moved to full SSA. In the latter
group, other sources of uncertainty can coexist with the explicit frame.

| Ledger image | Full SSA | Partial SSA | Register listings | Explicit frames | Open calls |
| --- | ---: | ---: | ---: | ---: | ---: |
| Stripped before | 514 | 39 | 32 | 17 | 50 |
| Stripped after | 520 | 33 | 32 | 14 | 50 |
| Named before | 502 | 52 | 31 | 18 | 49 |
| Named after | 508 | 46 | 31 | 15 | 49 |

Both builds retained all 585 addresses. Across 4,812 call records there
were no changed destinations, lost register arguments or newly incomplete
calls. No full SSA body regressed. Full SSA describes the representation.
Types and function signatures can still be incomplete.

The ARM64 and x86-64 benchmarks matched all eight previous score rows
across 464 function cases, with 188,032 checked returns, 21,696 memory
checks and 748 call argument checks. The expanded ARM64 report matched
byte for byte. These checks exercise generated programs. They cannot
verify every inferred argument or return in the ledger builds.

| Address | What changed |
| --- | --- |
| `0x10000e054` | A 96-byte local buffer retains the stores of four pointers and the later output copy. |
| `0x10000e568` | Zero presence words make both payload reads unreachable. X5 and X7 retain their argument positions. |
| `0x10001457c` | A leaf writes through X8 and preserves the input in X0 across the join. |
| `0x10001b10c` | A saved length bounds the byte store in a 464-byte buffer. The output helper preserves X0. |
| `0x100022ec8` | The packed load takes its address from X25 and writes X25 and three scratch registers. |
| `0x100033464` | A 32-byte record survives through a direct call sequence ending in a no-return call. |

Of the 22 remaining targeted functions, 13 have no explicit frame and
nine still have one. For example, `0x100008b6c` and `0x100009678` use
the same run count to index byte and word arrays. Proving the upper bound
requires tracking the count across a decrement, a spill, a reload and a
loop back edge. The decompiler retains both frames.

## Callee reads and forwarded arguments

The [31-site audit](quality/forwarding-31.csv) follows the direct calls
in the previous 14 stripped ledger functions with both an explicit frame
and incomplete calls. UDA recovered all 17 sites with incomplete
callee reads and all 14 with uncertain forwarded arguments. Five
functions in this group moved to full SSA. Three more improved outside
the group. Across the stripped image, explicit frames fell from 24 to 17.

| Ledger image | Full SSA | Partial SSA | Register listings | Open calls |
| --- | ---: | ---: | ---: | ---: |
| Stripped before | 506 | 47 | 32 | 86 |
| Stripped after | 514 | 39 | 32 | 50 |
| Named before | 494 | 60 | 31 | 79 |
| Named after | 502 | 52 | 31 | 49 |

Both images retained all 585 function addresses. Across 4,812 sites
there were no changes to destinations, losses of established register
arguments or newly incomplete calls. No full SSA body regressed.
The audit measures inference coverage. A complete argument list can
still be wrong, especially when the ultimate destination is dynamic.

All eight ARM64 and x86-64 score rows matched the previous build
across 464 function cases. The runs checked 188,032 returns, 21,696
memory outcomes and 748 call arguments. The separate expanded ARM64
report matched byte for byte. These generated cases provide regression
coverage. They do not supply ground truth for the ledger calls.

The last five sites depend on two observed method tables. Three calls
to `0x100022f94` pass a saved receiver and a target in X8. At
`0x100033470`, UDA now renders `sub_100023178(arg1, arg2)` and marks
the receiver and table as inferred. The same evidence recovers the
argument list at `0x10001ab7c`. Two separate indirect calls in the
original 14 functions remain open.

Of the 39 partial functions, two have both an open call and a frame,
nine have only open calls, 12 have only frames and 16 have neither.
Those 11 functions with open calls have six incomplete callee reads
and five unresolved indirect calls between them.
For example, both calls to the path printer in `0x100026500` now
have complete argument lists. X23 still reaches a join without a
proven definition, so the body stays partial.

## Indirect argument recovery

The [site audit](quality/indirect-31.csv) tracks the 31 incomplete indirect
calls in the previous group of 24 stripped functions with both an explicit
frame and open calls. Fourteen functions contained those sites. UDA now
infers the argument list at 29 of them and also closes one direct call.
All 31 destinations remain dynamic. The 24 functions went from 63 open
calls to 33. Eight moved to full SSA and ten lost their explicit frames.

| Ledger image | Full SSA | Partial SSA | Register listings | Open calls |
| --- | ---: | ---: | ---: | ---: |
| Stripped before | 498 | 55 | 32 | 116 |
| Stripped after | 506 | 47 | 32 | 86 |
| Named before | 487 | 67 | 31 | 109 |
| Named after | 494 | 60 | 31 | 79 |

Both runs kept all 585 addresses per image and all 4,812 call sites
combined. No established register argument disappeared, no target
changed, no complete call became partial and no full SSA body regressed.
The two remaining sites need different evidence.

* At `0x10002eaf8` the dispatch pointer comes from mutable storage.
  A scalar in W0 alone cannot establish the total argument count.
* At `0x1000335c0` incoming paths disagree about X4. Two candidate
  callees do not establish a common forwarding contract.

Of the 47 partial stripped functions, 14 have both blockers, 12 have
only open calls, seven have only explicit frames and 14 have neither.
The 14 with both blockers account for 17 sites with incomplete callee
reads, 14 with uncertain forwarded arguments and the two sites above.

The two architecture suites matched the prior UDA executable across
464 bodies, including 188,032 return checks, 21,696 memory checks and
748 argument checks. The generated ARM64 report matched byte for byte.
These checks do not independently validate every inferred ledger prototype.

## Call and frame recovery

The [33-function audit](quality/recovery-33.csv) follows every stripped
ledger function that had both an explicit stack frame and incomplete
calls in the preceding run. Nine now have full SSA. The group went from
85 incomplete calls to 63. Of the 22 recovered sites, 15 are indirect,
six had incomplete callee reads and one was variadic. All 15 indirect
destinations remain dynamic.

| Ledger image | Full SSA | Partial SSA | Register listings | Open calls |
| --- | ---: | ---: | ---: | ---: |
| Stripped before | 489 | 64 | 32 | 138 |
| Stripped after | 498 | 55 | 32 | 116 |
| Named before | 478 | 76 | 31 | 131 |
| Named after | 487 | 67 | 31 | 109 |

Both images retained all 585 function addresses. Across 4,812 call
sites, no target changed, no previously recovered register argument
disappeared and no complete call became partial. No full SSA body
regressed. Full SSA describes the body classification. Open prototypes,
unknown types and unresolved runtime targets can still appear.

Two formatters at `0x10002b5fc` and `0x10002be28` each recovered five
calls and replaced a 144-byte explicit frame with a 64-byte local
buffer. The second still reloads the context after an indirect call.
At `0x10002e9ec`, one call improved but eight remain incomplete.

Of the 55 remaining partial bodies, 24 have both blockers, 12 have
incomplete calls alone, seven have only an explicit frame and 12 have
neither. The 24 with both blockers account for 31 indirect calls,
18 incomplete callee reads and 14 uncertain forwarded argument lists.

The version 7 comparison covered 464 compiled cases across ARM64 and
x86-64. Aggregate listing metrics matched the previous build at all
four optimization levels on both targets. Checks covered 188,032 returns,
21,696 memory results, 748 call arguments and 86,784 listings. The
[generated suite](quality/expanded-arm64.json) matched its previous report
byte for byte across 81,920 return checks. The separate
[Darwin ARM64 fixtures](../crates/uda-analysis/tests/flow/contracts.rs)
exercise both matching and conflicting call evidence.

## Register and stack recovery

The [26-function audit](quality/recovery-26.csv) follows every previously
partial function with no open calls in the same stripped ledger. Five of
the 16 register and return cases and two of the ten frame cases now produce
full SSA. A third frame became a 32-byte buffer at `0x100018180`, but
two register inputs still reach a loop merge there. It remains partial.

| Ledger image | Full SSA | Partial SSA | Register listings | Open calls |
| --- | ---: | ---: | ---: | ---: |
| Stripped before | 482 | 71 | 32 | 138 |
| Stripped after | 489 | 64 | 32 | 138 |
| Named before | 466 | 88 | 31 | 131 |
| Named after | 478 | 76 | 31 | 131 |

All 585 addresses in each image were compared. No previously full SSA
function regressed. All 4,812 calls retained their targets. One site in
each image, `0x10002ac64`, lost its inferred X0 operand. The target is
a single RET and the next instruction overwrites X0. The call remains.
The atomic function at `0x10001d850` retains all eight atomic operations
in its listing. The copy helper at `0x100022f14` exposes both destination
registers and the 296-byte copy.

Of the 64 remaining partial functions, 33 have both an explicit frame and
open calls, 12 have open calls alone, seven have a frame without open calls,
and 12 have neither. The last group still needs register or return evidence.
The classification describes UDA's analysis coverage. It does not establish
source equivalence or measure parity with IDA.

The version 7 comparison with the preceding UDA build covered 464
compiled cases across ARM64 and x86-64. Aggregate listing metrics matched
the baseline at every optimization level. The suite checked 188,032
returns, 21,696 memory results, 748 call arguments and 86,784 listings.
The [generated ARM64 suite](quality/expanded-arm64.json) reproduced its
previous results across 81,920 return checks. The new assembly tests also
exercise empty and populated pair returns and reject a downstream read
of a forwarded payload.

## Expanded benchmark and remaining partial functions

The [per-function audit](quality/partial-expanded.csv) covers all 71
partial bodies in the stripped ledger. These categories are disjoint.

| Explicit stack frame | Open calls | Functions |
| --- | --- | ---: |
| Yes | Yes | 33 |
| Yes | No | 10 |
| No | Yes | 12 |
| No | No | 16 |

The last group still has an uncertain register or return value. The frame
count comes from the stack input in SSA, including bodies that do not print
a frame array. All 43 explicit frames remain. The earlier count of 34
covered only the intersection of explicit frames and open calls, which
now contains 33 functions.

Of 585 stripped functions, 482 remain typed, 71 partial and 32 register
listings. Incomplete calls fell from 142 to 138. All four recovered calls
belong to the register listing at `0x10001b2f0`. There are 71 unresolved
indirect targets, 40 incomplete callee reads, 26 cases of uncertain
forwarding and one variadic call. The named build went from 135 to 131
open calls. Across both images all 4,812 sites retained their targets and
argument registers. Of 34 changed listings in each image, 33 gained
function pointer declarations with an open prototype.

The existing version 7 comparison changed 17 of 232
[ARM64](quality/aarch64-apple-darwin-expanded.json) listings and zero of
232 [x86-64](quality/x86_64-linux-android-expanded.json) listings against
the previous UDA build. It checked 188,032 returns, 21,696 memory results
and 86,784 listings.

### Generated ARM64 suite

Run `cargo run --release --locked -p uda-analysis --example expanded`
on Apple silicon with Clang and strip installed. The
[generator](../crates/uda-analysis/examples/expanded.rs) compiles 160
variants of each of eight C function families at four optimization levels.
The [results](quality/expanded-arm64.json) cover 5,120 compiled functions
and their stripped copies. All 81,920 interpreter returns matched the
Rust reference calculations. Stripped addresses come from the matched
named build. The suite tests code recovery given an address and does
not measure function discovery. Its generated variants share code
patterns, so use the separate ledger audit to judge coverage on a
larger real program. The existing dynamic cases and dedicated assembly
tests cover callback dispatch.

## Call arguments and memory versions

The [site audit](quality/call-memory.csv) compares the same 585 functions
per image against the indexed record pass. The three recovered sites
per build pass local records to the same dispatch adapter. These argument
lists are inferred from independent callers. The callback target inside
the adapter remains unknown.

| Image | Open calls | Total calls | Typed | Partial | Register listings |
| --- | ---: | ---: | ---: | ---: | ---: |
| Stripped | 145 → 142 | 2,408 | 482 | 71 | 32 |
| Named | 138 → 135 | 2,404 | 466 | 88 | 31 |

All sites retained their targets and previously reported argument
registers. Of the 71 stripped partial bodies, 45 still contain open calls.
Across all stripped bodies, 71 calls lack a target, 44 have incomplete
callee reads, 26 depend on uncertain forwarding and one is variadic.

All 464 version 7 listings were unchanged against the preceding UDA
build. The [memory tests](../crates/uda-analysis/tests/flow/memory.rs)
also check returned values and both written words through a pointer-adjusting
wrapper. Conditional stores, narrower writes, overlapping fields and
possible aliases retain the affected loads.

## Indexed records and C++ receivers

Two of 585 functions changed in each ledger build compared with the
nested record pass. Both show indexed elements in place of byte arithmetic.

| Function | Bytes per element | Recovered field offsets in bytes |
| --- | ---: | --- |
| `0x10000ffa4` | 48 | 0, 8, 16, 24, 32, 40, 44 (writes) |
| `0x100023a20` | 24 | 8, 16, 20 (reads) |

These are inferred layouts. Neither sample establishes the original type
names. All 2,408 stripped and 2,404 named calls retained their targets
and argument registers. The stripped image still has 71 partial functions.

The 464 version 7 listings stayed unchanged. The new
[object tests](../crates/uda-analysis/tests/flow/objects.rs) separately
check a compiled C++ method with 32 array indices against its expected
results in the SSA interpreter, a three-hop pointer path across a direct
call and negative cases for overlaps, inconsistent strides and bounds.

## Nested records and expression recovery

The [changed listings](quality/nested.csv) cover 81 of 585 functions in
each ledger build compared with the preceding shared continuation pass.
The CSV counts printed expressions, so a row can change without affecting
any of these counts.

| Printed pattern | Stripped | Named |
| --- | ---: | ---: |
| Record pointer declarations | 66 → 73 | 66 → 73 |
| Field accesses | 248 → 250 | 248 → 250 |
| Assignments to load temporaries | 5,548 → 5,493 | 5,538 → 5,483 |
| Duplicate `u32(u32(` casts | 157 → 0 | 157 → 0 |

The compiled ARM64 wrapper test demonstrates a chained field access.
Neither ledger build printed that exact pattern. The 2,408 stripped and
2,404 named calls retained their targets and previously reported argument
registers. Body classifications stayed the same, including 71 partial
stripped bodies and 88 partial named bodies.

The version 7 comparison used the preceding UDA release build as its
baseline. Zero of 232 [ARM64](quality/aarch64-apple-darwin-nested.json)
and seven of 232 [x86-64](quality/x86_64-linux-android-nested.json)
listings changed. The runs completed 188,032 return checks, 21,696
memory checks and 86,784 listing checks. These checks cover the compiled
fixtures and do not establish correctness for every ledger function.

## Shared continuations and scalar method arguments

The [73-function audit](quality/partial-73.csv) tracks the previous
partial bodies. Two now have typed bodies. A third function,
`0x10002a788`, previously fell back to registers and now has a typed
body with a result buffer.

| 585 functions per image | Typed SSA | Partial SSA | Registers | Open calls | Explicit frames |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-ph73.json) | 479 → 482 | 73 → 71 | 33 → 32 | 146 → 145 | 44 → 43 |
| [Named](quality/ledger-ph73.json) | 465 → 466 | 89 → 88 | 31 | 139 → 138 | 43 → 42 |

The formatter at `0x100029230` now has argument lists for all 18 calls.
UDA infers a pointer to a local word and a formatter argument at
`0x100029b38`. The entry signature remains open. Proving that the
failure handler at `0x100029c7c` cannot return removes a spurious
`x1` value. The same control flow change also recovers the stripped
error handler at `0x10002d084`.

Of the 71 remaining partial functions, 34 have open calls and explicit
frames, 12 have open calls alone, nine have explicit frames alone and
16 have neither. These categories track only those two blockers.

The [ARM64](quality/aarch64-apple-darwin-ph73.json) and
[x86-64](quality/x86_64-linux-android-ph73.json) comparisons matched the
previous UDA build on all 464 listings. The ledger retained all 2,408
stripped and 2,404 named call sites, their destinations and previously
observed input registers.

## Unresolved calls and stack frames

The [76-function audit](quality/partial-76.csv) includes all 50 stripped
functions with unresolved calls. Of those, 38 also had explicit stack
frames. The three newly typed bodies all came from that overlap.

| 585 functions per image | Typed SSA | Partial SSA | Registers | Open calls | Explicit frames |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-ph76.json) | 476 → 479 | 76 → 73 | 33 | 159 → 146 | 47 → 44 |
| [Named](quality/ledger-ph76.json) | 462 → 465 | 92 → 89 | 31 | 152 → 139 | 46 → 43 |

- `0x10001a564` passes a tagged record and receives a bounded result from
  a helper with a tail exit. The output remains memory-backed.
- `0x10001f4a8` passes a receiver and a pointer to two initialized fields.
  Its entry signature remains open.
- `0x10001f72c` combines a tagged record and two immutable slice calls.
- `0x100029230` still has one open call out of the original nine. The
  unresolved register has several reaching definitions, including
  clobbers. Its explicit frame remains visible.

The new call bounds are inferred per invocation. The dynamic targets
remain dynamic. All 2,408 stripped and 2,404 named call sites retained
their targets and previously observed argument registers.

Of the 73 remaining partial bodies, 35 have both open calls and explicit
frames, 12 have open calls alone, nine have explicit frames alone and 17
have neither. These categories only track those two blockers.

Fresh sessions agreed on body classifications and call inputs for all
76 functions. The [ARM64](quality/aarch64-apple-darwin-ph76.json) and
[x86-64](quality/x86_64-linux-android-ph76.json) runs matched the
previous UDA build on all 464 listings. They covered 188,032 return
checks, 21,696 memory checks and 86,784 listing checks. These runs
measure regressions against UDA. No fresh IDA comparison was performed.

## Register lifetimes and paired returns

The [80-function audit](quality/partial-80.csv) compares the previous
stripped build with a full run and individual fresh CLI sessions. All
80 classifications and call input lists agreed between the two new runs.
The priority column marks four callers from the previous forwarding group
with no open calls. One of those four now has a typed body.

| 585 functions per image | Typed SSA | Partial SSA | Registers | Open calls | Explicit frames |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-ph80.json) | 472 → 476 | 80 → 76 | 33 | 159 | 48 → 47 |
| [Named](quality/ledger-ph80.json) | 459 → 462 | 95 → 92 | 31 | 152 | 47 → 46 |

The helper at `0x100023704` now returns a pair. Seven uses in
`0x100016c28` recover the length register. This caller remains partial
with symbols. Two other callers pass provably unused arguments through
terminal wrappers. A fourth publishes a tagged local through an atomic
operation. Two of the four recovered stripped bodies still have open
entry signatures. No typed body regressed. The paired helper now uses
a shared exit with explicit jumps.

Of the 76 partial bodies, 38 have both open calls and explicit frames,
12 have open calls alone, nine have frames alone and 17 have neither.
These categories only count those two blockers.

The [ARM64](quality/aarch64-apple-darwin-ph80.json) and
[x86-64](quality/x86_64-linux-android-ph80.json) comparisons against the
previous UDA build left all 464 listings unchanged across 188,032 return
checks, 21,696 memory checks and 86,784 listing checks. The new patterns
have separate regression tests. This run did not compare against IDA.

## Forwarding through wrappers and local frames

The [87-function audit](quality/partial-87.csv) marks the 18 original
functions with only forwarding uncertainty at their open calls. Sixteen
of those had explicit frames. The groups overlap.

| Within those 18 stripped functions | Before | After |
| --- | ---: | ---: |
| Partial bodies | 18 | 11 |
| Functions with open calls | 18 | 7 |
| Open calls | 32 | 12 |
| Explicit frames | 16 | 8 |

Three recovered bodies use a caller-supplied callback table through
wrappers. Two rely on repeated calls on the same receiver. One passes
a byte pointer and length through an adapter. One relies on checking
the callee's local stack accesses. Six of the seven still have an open
entry signature. Another four have no open calls but still have missing
values or explicit frames. For example, all nine calls to the same
helper in `0x100011448` now have bounded inputs. The enclosing function
still has uncertain results and register values across calls.

| 585 functions per image | Typed SSA | Partial SSA | Register listings | Open calls | Explicit frames |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-ph87.json) | 465 → 472 | 87 → 80 | 33 | 189 → 159 | 56 → 48 |
| [Named](quality/ledger-ph87.json) | 452 → 459 | 102 → 95 | 31 | 177 → 152 | 53 → 47 |

Fresh CLI sessions matched the batch classification, call addresses,
targets, argument registers and open-call decisions for all 87 stripped
functions. Both images retained all prior call sites, targets and argument
registers (2,408 stripped and 2,404 named). No previously closed call
reopened. Two previously typed stripped listings gained evidence comments.
All other previously typed listings were identical.

The version 7 [ARM64](quality/aarch64-apple-darwin-ph87.json) and
[x86-64](quality/x86_64-linux-android-ph87.json) runs produced identical
listings across both UDA builds for 464 cases. They passed 188,032
return checks, 21,696 memory checks and 86,784 listing checks. These
are regression checks. The ledger audit measures coverage without a
runtime oracle or a new IDA comparison.

## Interprocedural buffer lengths

The [93-function audit](quality/partial-93.csv) records six newly typed
bodies. All six came from the 14 explicit frames with no open calls.
Three still have incomplete entry signatures in the stripped image.
Fresh CLI sessions reproduced the batch classifications at all 93 addresses.

| 585 functions per image | Typed SSA | Partial SSA | Register listings | Open calls | Explicit frames |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-ph93.json) | 459 → 465 | 93 → 87 | 33 | 189 | 62 → 56 |
| [Named](quality/ledger-ph93.json) | 446 → 452 | 108 → 102 | 31 | 177 | 59 → 53 |

Two callers use a returned byte as an end position. The helper writes
2, 10 or 129. A guard excludes 129 before the indexed read, leaving a
maximum byte index of 9. Two more callers use a formatter's returned
offset, including one that joins two reverse-writing loops. The last two
fixes account for fixed-width output reads and stores after stack release.

Both images retained all call sites, targets and prior argument registers
(2,408 stripped and 2,404 named). Of the 87 remaining partial functions,
61 have open calls. The 18 blocked solely by forwarding at their open
calls remain unresolved. Eight of the 26 without open calls retain frames.

The version 7 [ARM64](quality/aarch64-apple-darwin-ph93.json) and
[x86-64](quality/x86_64-linux-android-ph93.json) comparisons produced
identical listings across UDA builds for all 464 cases, including 48
runtime cases. The benchmark covers 188,032 return checks, 21,696 memory
checks and 86,784 listing checks. The ledger audit measures recovery
and consistency. It does not establish runtime equivalence for those six
bodies or compare them directly with IDA.

## Forwarded arguments and explicit frames

The [105-function audit](quality/partial-105.csv) compares the same
stripped ledger addresses in both builds. Twelve partial functions now
produce typed SSA. Seven of those still have an open entry signature.
The audit records each remaining blocker and identifies the newly
recovered bodies by mechanism.

| Original group | Before | Still partial | Recovered |
| --- | ---: | ---: | ---: |
| Forwarded uncertainty as the only open-call reason | 25 | 18 | 7 |
| Explicit frame with no open calls | 19 | 14 | 5 |
| Other partial bodies | 61 | 61 | 0 |

Four callers saved and reloaded paired vector registers around a call.
The other three call fixes cover a private slot across ordered memory
accesses, a nested receiver adapter and a wrapper with no register inputs.
Three small helpers now expose caller storage as an inferred input. The
other two frame fixes cover a tail-only allocation and a counted pointer
walk. Of the 18 remaining forwarding cases, 16 still have explicit frames.

| 585 functions per image | Typed SSA | Partial SSA | Register listings | Open calls | Explicit frames |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-ph105.json) | 447 → 459 | 105 → 93 | 33 | 196 → 189 | 74 → 62 |
| [Named](quality/ledger-ph105.json) | 438 → 446 | 116 → 108 | 31 | 180 → 177 | 67 → 59 |

Fresh CLI processes matched the batch classification, call addresses,
targets, argument registers and open-call decisions for all 105 functions.
The named and stripped images retained every prior call target and argument
register. All previously typed listings remained identical in each image.

The version 7 [ARM64](quality/aarch64-apple-darwin-ph105.json) and
[x86-64](quality/x86_64-linux-android-ph105.json) runs produced identical
listings across the two UDA builds for all 464 cases. They passed 188,032
return checks, 21,696 memory checks and 86,784 compiled listing checks.
The ledger measures coverage. Its inferred arguments and frame boundaries
have no source-level execution oracle in this audit.

## Shared callees and loop bounds

The [109-function audit](quality/partial-109.csv) tracks all previously
partial bodies in the stripped ledger. Four became typed SSA. Two use a
shared helper with an inferred argument count. Two now have bounded stack
indices. Three of the four retain an open entry signature.

| 585 functions per image | Typed SSA | Partial SSA | Register listings | Open calls | Explicit frames |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-ph109.json) | 443 → 447 | 109 → 105 | 33 | 202 → 196 | 76 → 74 |
| [Named](quality/ledger-ph109.json) | 434 → 438 | 120 → 116 | 31 | 186 → 180 | 69 → 67 |

Fresh CLI sessions matched all 109 batch classifications, call addresses,
targets, argument registers and open-call decisions. Both images kept all
prior call targets and argument registers. Previously typed listings
changed only in comments and whitespace. Of 105 remaining partial bodies,
68 have open calls and 37 have none. Of those 37, 19 retain explicit frames.

## Version 7 benchmark

Compare source, the previous UDA build, current UDA and IDA Professional
9.4 in the [ARM64 report](quality/aarch64-apple-darwin-v7.html) and
[x86-64 report](quality/x86_64-linux-android-v7.html). Try `shared_join`
on ARM64 at O0 and `bounded_sum` on x86-64 at O1. Each report uses the
same compiled inputs across the three decompilers.

The [ARM64 scores](quality/aarch64-apple-darwin-v7.json) and
[x86-64 scores](quality/x86_64-linux-android-v7.json) cover 58 functions
at four optimization levels per architecture. The additions include two
loops, six shared-callee cases and two runtime callback cases.

* All 416 deterministic cases produced typed SSA without graph warnings
  or unknown types. The runner checked 832 input registers, 374 call
  destinations and 748 argument registers.
* The SSA interpreter passed 188,032 return checks and 21,696 memory
  checks. Compiling and executing 24 selected UDA listings per build
  passed 86,784 result checks.
* The 48 runtime callback cases kept 74 sites dynamic. These cases check
  for invented destinations and are excluded from execution totals.

| Listing measure across 464 cases | Prior UDA | Current UDA | IDA 9.4 |
| --- | ---: | ---: | ---: |
| Local declarations | 841 | 821 | 668 |
| Estimated single-use locals | 333 | 327 | 201 |
| Explicit casts | 849 | 536 | 801 |
| Gotos | 0 | 0 | 3 |

ARM64 lost 56 declarations and x86-64 gained 36. The counts depend on
how each tool prints types and registers. Only UDA underwent execution
checks against the source fixtures. The ledger audit measures coverage
separately from this controlled benchmark.

## Stack variables and register lifetimes

The [121-function audit](quality/partial-121.csv) follows each previously
partial body in the stripped ledger. Twelve moved to typed SSA. Of those,
one still has an open entry signature. Fresh CLI processes reproduced
the batch classifications, call addresses, destinations, argument registers
and open-call status for all 121.

| 585 functions per image | Typed SSA | Partial SSA | Register listings | Explicit frames | Open calls |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-ph121.json) | 431 → 443 | 121 → 109 | 33 | 88 → 76 | 202 |
| [Named](quality/ledger-ph121.json) | 421 → 434 | 133 → 120 | 31 | 84 → 69 | 186 |

Six recoveries involved hidden output buffers, two conditional pointer
moves, two pointer spills, one shared return and one status-dependent
second register result. The last one removed two unknown values in
`sub_100000b34`. One additional function shed its frame but still uses
unresolved registers after calls. Both images retained the pseudocode of
every previously typed body, all call targets and all prior argument registers.

All twelve gains came from the 50 functions with no open calls.
Of the 38 still partial in that group, 20 retain explicit frames.
Another 71 partial functions have unresolved calls.

The [ARM64](quality/aarch64-apple-darwin-ph121.json) and
[x86-64](quality/x86_64-linux-android-ph121.json) runs compared the two
UDA builds on the same freshly compiled inputs. All 384 listings were
unchanged. The four ARM64 image hashes differ from the archived version 6
images. The [version 6 IDA reports](#version-6-benchmark) remain historical.
The new flow tests cover cases outside that corpus, including a pointer
saved on one branch, a call that writes through X8, a guarded second
result, a partial overwrite and an index that exceeds the buffer by one byte.

## Dispatch and output buffers

The [function audit](quality/partial-128.csv) follows every previously
partial body in the stripped ledger. Seven moved to typed SSA. Six of
those seven still have an open entry signature. Fresh CLI processes
matched the batch rendering category, call addresses, destinations and
open-call status for all 128. The 424 already typed bodies retained
identical pseudocode.

| 585 functions per image | Typed SSA | Partial SSA | Register listings | Open calls | Explicit frames |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-ph128.json) | 424 → 431 | 128 → 121 | 33 | 220 → 202 | 92 → 88 |
| [Named](quality/ledger-ph128.json) | 414 → 421 | 140 → 133 | 31 | 204 → 186 | 88 → 84 |

The [18 recovered argument lists](quality/dispatch-sites-128.csv)
include eight dispatch sites with independent caller evidence, six
receiver and slice pairs, two calls through wrappers around those pairs,
one candidate agreement and one forwarded argument count. These are
inferences. Both images kept all call addresses, previously identified
argument registers and destinations, including dynamic destinations.
The stripped image still has 106 dynamic calls. Of the 202 open argument
lists, 74 involve indirect calls, 64 inherit uncertainty from another
function, 63 lack complete callee reads and one involves variadic arguments.

Of the 121 remaining partial bodies, 71 contain an open call. Of the
other 50, 32 retain an explicit frame. A change in call analysis alone
cannot address the entire remaining group.

## Version 6 benchmark

Compare Rust source, the preceding UDA build, current UDA and IDA
Professional 9.4 in the [ARM64 report](quality/aarch64-apple-darwin-v6.html)
and [x86-64 report](quality/x86_64-linux-android-v6.html). Try
`deep_pair` on x86-64 at O0 for a shared callee and `repeat_slot` on
ARM64 at O3 for a runtime callback.

The [ARM64 scores](quality/aarch64-apple-darwin-v6.json) and
[x86-64 scores](quality/x86_64-linux-android-v6.json) cover 48 Rust
functions at four optimization levels each. Eight new functions exercise
call chains, loops and joins. Four more take runtime callbacks.

* All 352 deterministic cases produced typed SSA without graph warnings.
  The runner checked 704 input registers, 278 call destinations and
  556 call argument registers.
* The SSA interpreter passed 159,104 return checks and 21,696 memory
  checks. Compiling and running 16 selected UDA listings per build
  passed 57,856 result checks.
* The 32 runtime callback cases kept all 50 call sites dynamic. These
  cases check for invented destinations. They are excluded from the
  typed and execution counts.

| Listing measure across 384 cases | Prior UDA | Current UDA | IDA 9.4 |
| --- | ---: | ---: | ---: |
| Local declarations | 619 | 643 | 523 |
| Estimated single-use locals | 228 | 242 | 150 |
| Explicit casts | 585 | 467 | 711 |
| Gotos | 0 | 0 | 3 |

Seven x86-64 O0 listings account for the increase in declarations.
The counter recognizes typed locals more readily than register
assignments. The comparison measures printed text. Only UDA output
was checked against the Rust fixtures for behaviour.
See [reproduction instructions](#reproduce-a-comparison).

## Arguments across function boundaries

The [function audit](quality/partial-148.csv) follows the 148 previously
partial functions in the stripped image. **20 moved to typed SSA**.
Fresh CLI processes reproduced the batch classification, call targets
and open-call status for all 148 functions.
The [call audit](quality/argument-sites.csv) lists all 34 newly resolved
argument lists and the evidence used at each instruction.

| 585 functions per image | Typed SSA | Partial SSA | Register listings | Open calls | Explicit frames |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-args148.json) | 404 → 424 | 148 → 128 | 33 | 254 → 220 | 101 → 92 |
| [Named](quality/ledger-args148.json) | 404 → 414 | 150 → 140 | 31 | 223 → 204 | 91 → 88 |

All 2,408 stripped calls and 2,404 named calls retained their addresses,
targets and previously identified argument registers. Neither image lost
a typed function. All 404 previously typed listings in each image had
identical pseudocode. The named and stripped analyses use different
signature evidence, so their gains differ.

| Primary change in the stripped listing | Functions |
| --- | ---: |
| Separated caller stores from callee stack inputs | 6 |
| Traced register bounds through direct wrappers | 4 |
| Checked a conditional second result across three functions | 4 |
| Recovered pair and context arguments from matching tail adapters | 3 |
| Followed aligned record arguments and a forwarding wrapper | 3 |

For example, at `0x100024624` UDA now projects a second result from
one invocation. The caller filters out -1. The consumer at `0x100034268`
ignores the second word when the first is zero. This recovery depends
on both checks. In 16 of the 20 newly typed listings, the enclosing
function still has an open input signature. The inferred operand lists
are local to individual calls.

The 128 remaining partial functions include 78 with 171 open calls
and 50 with other blockers only. Those calls comprise 61 incomplete
callee reads, 59 unknown indirect targets, 50 forwarded uncertainties
and one variadic call. The total of 220 also includes 49 calls in
register listings.

The [version 5 comparison](#version-5-benchmark) retained the same
surface totals on 288 cases, with 130,176 return and 21,696 memory
checks. The ARM64 flow tests cover conflicting higher writes, missing
witnesses, tagged paths, stack reads, split guards and pointer records.

## Indexed loops and machine results

The [157-function audit](quality/partial-157.csv) tracks every stripped
function previously classified as partial SSA. Each classification matched
a fresh CLI process. Nine moved to typed SSA. Four use ordered stack arrays,
four return registers plus a condition and one returns registers alone.
The named image also recovered a tail wrapper that reads the caller’s X8.

| 585 functions per image | Typed SSA | Partial SSA | Register listings | Open calls | Explicit frames |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-loops157.json) | 395 → 404 | 157 → 148 | 33 | 254 | 110 → 101 |
| [Named](quality/ledger-loops157.json) | 394 → 404 | 159 → 150 | 32 → 31 | 223 | 100 → 91 |

All 2,408 stripped and 2,404 named call addresses retained their targets.
In each image 14 calls to the five helpers lost a presumed X0 argument.
None of those helpers read X0. At `0x1000156e8` the caller now receives
X8, X9 and a carry condition from one call to `0x100022f64`. This is
an inference from observed callers. Unseen users could consume other flags.

Of the 148 remaining partial functions, 100 have open arguments and 48
have other blockers only. The categories in the audit can overlap.
The [version 5 benchmark](#version-5-benchmark) retained the previous
surface totals across both targets, with 130,176 return checks and 21,696
memory checks. Those cases do not measure the ledger improvements directly.
The ARM64 flow fixtures separately exercise returned predicates, local
comparisons, unsigned index bounds and rejected ambiguous cases.

## Partial functions with complete call arguments

The [per-function audit](quality/partial-89.csv) follows the 89 stripped
functions previously rendered as partial SSA despite having no open
call arguments. **33 moved to typed SSA** and 56 remain partial.
Each of the 89 matched its batch classification when decompiled in a fresh
process. All 89 had the same set of normal call addresses as the named
build. The named build also rendered all 33 recovered bodies as typed SSA.

| Main change | Recovered bodies |
| --- | ---: |
| Implicit inputs to compiler-outlined helpers | 13 |
| Non-returning calls in adjacent failure blocks | 12 |
| Bounds on writes through saved result pointers | 5 |
| Store-only locals separated from saved registers | 2 |
| Conditional branch after restoring a frame | 1 |

At `0x100022e3c`, UDA now labels `caller_x19` as an implicit input
and shows its use in the tail call. The named build identifies the
function as `_OUTLINED_FUNCTION_0`. The inference uses direct caller
observations and works without that symbol.

| 585 functions per image | Typed SSA | Partial SSA | Register listings | Open calls | Explicit frames |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-frames89.json) | 359 → 395 | 192 → 157 | 34 → 33 | 257 → 254 | 130 → 110 |
| [Named](quality/ledger-frames89.json) | 367 → 394 | 186 → 159 | 32 | 223 | 121 → 100 |

Outside the 89, two more partial functions and one register listing
moved to typed SSA in the stripped build. One other partial function
now has no open calls, bringing that group to 57. Of the original 56
still partial, 39 retain an explicit stack frame. These categories can
overlap with unknown values on entry or after calls.

The stripped normal-flow graph now has 2,408 calls, down from 2,464.
Of the 56 excluded sites, 54 were already absent from the previous named
graph. The other two are cleanup instructions following the non-returning
panic handler in `0x10000e4b0`. The named graph went from 2,407 to
2,404 calls. Neither graph models exception-only transfers. The bytes
remain in disassembly. Every retained call kept its destination and
previously recovered argument registers. No bounded site reopened.

The 288-case side-by-side comparison retained the same aggregate UDA
metrics. The coverage change here is measured on the two ledger images.
Typed SSA indicates a successful reconstruction under UDA's checks.
It does not establish source equivalence or IDA parity.

## Indirect call arguments and destinations

The [108-site audit](quality/indirect-sites.csv) records one row per
previously open callback in the stripped ledger. UDA identified two
thread-local accessors and inferred argument lists for 25 other calls.
Another two direct calls inherited more precise callee reads.

| 585 functions per image | Typed SSA | Partial SSA | Register listings | Open calls | Explicit frames |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-callbacks.json) | 353 → 359 | 198 → 192 | 34 | 286 → 257 | 133 → 130 |
| [Named](quality/ledger-callbacks.json) | 362 → 367 | 191 → 186 | 32 | 252 → 223 | 122 → 121 |

| Evidence for the original 108 | Calls |
| --- | ---: |
| Verified thread-local descriptor and thunk | 2 |
| Fresh setup matching reads of observed candidate functions | 6 |
| Constant UTF-8 slice with higher registers clobbered on every path | 16 |
| Guarded cleanup with matching receiver and table metadata | 3 |
| Argument list still open | 81 |

**106 destinations remain dynamic.** Of the 22 calls with candidate
addresses, 13 have one observed destination and nine have several.
The six argument lists inferred from candidates overlap this set.
At `0x100000948`, UDA shows `(*arg1)(12, 45)` and suggests
`0x1000009b4`. Another caller could supply a different callback.
No candidate became a direct edge. The existing contextual reverse
index still reports 46 edges across 18 instructions, including tails.

All 2,464 stripped and 2,407 named calls retained their addresses,
direct targets and previously recovered input registers. No bounded
call reopened. These counts describe static recovery. They do not
establish source equivalence. The 288-case IDA comparison retained
the same UDA surface metrics and contained no indirect calls.
The callback fixtures exercise conflicting installations, incomplete
searches, stack arguments, register overwrites and mismatched guards.

Of the 192 partial stripped functions, 103 still have open calls.
Only 27 have open indirect argument lists. The 257 open calls comprise
93 incomplete callee reads, 82 forwarded uncertainties, 81 indirect
calls and one variadic call.

## Indexed buffers and callbacks

The [stripped call audit](quality/indexed-calls.csv) tracks 33 newly
bounded calls. Eleven use indexed stack buffers. Another 22 inherit
argument bounds through wrappers. Together these changes moved 21
functions to typed SSA. The other affected functions can still have
unresolved calls, frame accesses or unknown register values.

| 585 functions per image | Typed SSA | Partial SSA | Register listings | Open calls | Explicit frames |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-indexed.json) | 332 → 353 | 219 → 198 | 34 | 319 → 286 | 150 → 133 |
| [Named](quality/ledger-indexed.json) | 339 → 362 | 214 → 191 | 32 | 287 → 252 | 141 → 122 |

Both images retain all 44 previous contextual edges. At `0x100022d7c`,
two incoming paths supply different callbacks, `0x10000e69c` and
`0x10000e6a8`. The reverse index now has 46 candidate edges across
18 instructions. The generic listing keeps the indirect call. These
candidates are static inferences and may depend on runtime inputs.

All 2,464 stripped and 2,407 named calls retained their addresses,
targets and previously recovered input registers. No previously
bounded call became partial. Of 198 remaining partial bodies, 111
contain open calls. The stripped image has 108 unresolved indirect
targets, 95 incomplete callee reads, 82 forwarded uncertainties and
one variadic call. At `0x10002f9b8` one path calls a separate writer
and uses the returned index. That case still needs a bound on the
helper's return value.

## Incomplete callee reads

The [audit of all 149 stripped calls](quality/dispatch-reads.csv) covers
31 destinations. UDA inferred bounds for 43 calls, and 31 functions
moved from partial to typed SSA. The audit keeps the original inputs,
new inputs, remaining possibilities and private store addresses.

| 585 functions per image | Typed SSA | Partial SSA | Register listings | Incomplete callee reads | All partial calls | Explicit frames |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-reads.json) | 301 → 332 | 250 → 219 | 34 | 149 → 106 | 362 → 319 | 164 → 150 |
| [Named](quality/ledger-reads.json) | 312 → 339 | 241 → 214 | 32 | 143 → 105 | 325 → 287 | 155 → 141 |

| Evidence at stripped calls | Sites |
| --- | ---: |
| Observed register reads supported by independent callers | 13 |
| Tagged stack record with matching layouts at displaced addresses | 13 |
| Tail adapter with corroborated register inputs | 12 |
| Address passed in X0 and a field read back after the call | 5 |

At `0x10002c3e0` the wrapper replaces X3 with its branch address.
Twelve callers supply enough evidence to display X1 and X2 as inferred
inputs alongside X0. The callback destination remains unknown. The
[analysis rules](decompiler.md#dispatch-argument-inference) describe the
assumptions. Typed SSA can still have an open function header.

All 2,464 stripped and 2,407 named calls retained their addresses, targets
and previously recovered input registers. No previously bounded call
became partial. Among the remaining 319 stripped calls, 108 have an
indirect target, 106 have incomplete callee reads, 104 have forwarded
uncertainty and one is variadic. Indexed stores through stack aliases
remain a blocker at `0x10002ba7c`.

## Private stack storage and conditional results

All 121 observed calls to `0x10002ffc4` in the stripped ledger now have
bounded inputs. The [27 previously open calls](quality/private-stack-sites.csv)
retain X0, X1 and X2. At 24 sites, evidence for a private stack object lets
the existing register analysis proceed. At three, a checked two-word result
supplies X1 on the nonzero path. These counts describe site-specific
inferences. The wrapper still has an open signature.

| 585 functions per image | Typed SSA | Partial SSA | Register listings | Forwarded uncertainty | All partial calls | Explicit frames |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-private.json) | 295 → 301 | 256 → 250 | 34 | 155 → 104 | 417 → 362 | 170 → 164 |
| [Named](quality/ledger-private.json) | 310 → 312 | 243 → 241 | 32 | 76 → 73 | 332 → 325 | 157 → 155 |

The 27 sites span five callers. Three gained typed bodies. Other issues
remain at `0x10002615c` and `0x100027724`. Across the full stripped image,
28 additional sites closed. Of 250 remaining partial bodies, 168 have open
calls. The 362 open calls comprise 149 incomplete callee reads, 108 indirect
targets, 104 forwarded uncertainties and one variadic call.

Comparing 2,464 stripped and 2,407 named calls against the previous run
found no changed targets, lost register inputs or newly partial calls.
All 288 UDA listings in the [version 5 benchmark](#version-5-benchmark)
were unchanged. That suite checks for regressions. The ledger audit and
targeted ARM64 tests exercise the new behavior.

## Forwarded register dependencies

UDA bounded 40 of the original 195 calls on the stripped ledger. The
[per-instruction audit](quality/forwarded-sites.csv) records each caller,
destination, recovered inputs, evidence and rendering change. It separates
the 22 calls explained by a constant branch from 18 inferred counts.
The latter depend on a consistent calling convention across observed
callers. They remain labelled in pseudocode.

| 585 functions per image | Typed SSA | Partial SSA | Register listings | Forwarded uncertainty | All partial calls |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-dependencies.json) | 276 → 295 | 275 → 256 | 34 | 195 → 155 | 457 → 417 |
| [Named](quality/ledger-dependencies.json) | 310 | 243 | 32 | 76 | 332 |

Eleven functions gained typed listings through branch selection. Eight
more gained them through caller evidence. All previously typed functions
remained typed. All 2,464 stripped and 2,407 named call sites retained
their addresses, destinations and previously observed argument registers.
The ledger has no independent oracle for the inferred counts.

### Example from the stripped build

The call at `0x1000332fc` sets X0 to zero. Its destination branches on
X0. Only the nonzero path forwards to the open call at `0x100034278`.
The zero path calls a nonreturning function. Previously UDA merged a
fictitious return value from that call with the nonzero path and carried
an unknown X1 through the join. The new listing separates the paths.

```c
noreturn sub_100034268(bits64 arg1, bits64 arg2, ...) {
    if (arg1 != 0) {
        /* forwarded argument count inferred from independent callers */
        sub_100034250(arg1, arg2); /* noreturn 0x100034278 */
    } else {
        sub_10003427c(); /* noreturn 0x100034274 */
    }
}
```

The calling function now prints `sub_100034268(0, arg2)` at that site.
Its callers also benefit. The generic destination keeps its open header.

The [version 5 benchmark](#version-5-benchmark) produced identical UDA
text across all 288 cases on a fresh run against the preceding release
and IDA 9.4. The new [branch tests](../crates/uda-analysis/tests/flow/recovery.rs)
and [caller tests](../crates/uda-analysis/tests/flow/signatures.rs)
exercise the changes directly. They include reversed conditions,
register width, overwrites, mixed paths, cycles, insufficient witnesses,
conflicting setup and a returning alternative at a shared exit.

Of 256 remaining partial functions, 176 have an incomplete call. The
largest group still forwarding uncertainty has 27 calls to
`0x10002ffc4`. A local store can resemble an outgoing stack argument,
and some paths lack a usable input. Those cases still need evidence.

## Program analysis and stack recovery

| 585 ledger functions per build | Typed SSA | Partial SSA | Register listings | Incomplete calls | Explicit frames |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-program.json) | 271 → 276 | 280 → 275 | 34 | 458 → 457 | 187 → 180 |
| [Named](quality/ledger-program.json) | 303 → 310 | 250 → 243 | 32 | 333 → 332 | 167 → 157 |

Both runs retained every previously typed function, observed register
argument and call destination by address. No previously complete call
became partial. The ledger measures coverage. It does not supply a
source-level correctness oracle.

On the stripped image, three functions now hide balanced saves on
paths that rejoin a shared exit. Two others recover a local output
buffer written conditionally through X8. For example, the caller at
`0x1000273d4` saves its own output pointer, reuses X8 for a 16-byte
local, and reads different fields according to the tag. UDA keeps
those reads conditional. The [analysis notes](decompiler.md#return-values-and-stack-locals)
describe the bounds and the cases that keep an explicit frame.

199 of the remaining 275 partial functions contain incomplete calls.
Of 457 incomplete sites, 195 forward uncertainty through another
function, 153 have incomplete evidence about callee reads, 108 have
unknown indirect targets and one has unresolved variadic arguments.
The new caller observations include 307 additional 64-bit result views
on this build. These are hints about how callers use results. A 64-bit
copy alone cannot establish a return type.

### Version 5 benchmark

Open the [ARM64 comparison](quality/aarch64-apple-darwin-v5.html)
or the [x86-64 comparison](quality/x86_64-linux-android-v5.html).
Both include source, the pre-change UDA release, current UDA and
IDA Professional 9.4. Try `pass_pair` at O0 on x86-64. The earlier
listing exposed an alignment push, a narrow spill and an unused pop.
The new listing retains the call and adds its result to the second
argument. All six new x86-64 O0 wrappers now have typed bodies.

The [ARM64 scores](quality/aarch64-apple-darwin-v5.json) and
[x86-64 scores](quality/x86_64-linux-android-v5.json) cover 36 functions
at four optimization levels on two architectures. All 288 cases
produced typed SSA without warnings. The six new functions exercise
argument reordering, forwarding, saved values and joins across calls.

| Check | Passed |
| --- | ---: |
| Input registers in ABI order | 576 |
| Call argument registers in ABI order | 240 |
| Direct call destinations | 120 |
| Interpreted SSA results | 130,176 |
| Memory comparisons | 21,696 |
| Compiled UDA listing results | 39,776 |

The [listing test](../crates/uda-analysis/benchmarks/listings.rs)
compiles 11 known integer listings together, including all six new
wrappers and the arithmetic leaf they call. It checks 452 input pairs
per listing per build. The flow tests separately cover conflicting
observations, cycles, overlapping spills, calls that modify memory and
conditional output writes. The benchmark checks argument placement and
observable behaviour. It cannot establish the original source names or
a unique mapping from machine storage to source variables.

| Listing measure | Prior UDA | Current UDA | IDA 9.4 |
| --- | ---: | ---: | ---: |
| Local declarations | 341 | 353 | 414 |
| Estimated single-use locals | 108 | 117 | 138 |
| Explicit casts | 292 | 222 | 603 |
| Gotos | 0 | 0 | 3 |

The declaration counter recognizes typed locals more readily than
register assignments. The additional declarations came from the six
newly typed listings. The ARM64 totals stayed unchanged. IDA serves
as a visual comparison. Only UDA is checked against the source oracle.

## ARM64 callback and argument propagation

| Ledger build | Typed SSA | Partial SSA | Register listings | Incomplete calls |
| --- | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-indirect.json) | 270 → 271 | 281 → 280 | 34 | 459 → 458 |
| [Named](quality/ledger-indirect.json) | 302 → 303 | 251 → 250 | 32 | 334 → 333 |

Both builds retained all previously typed entries, observed register
inputs and existing call destinations. The stripped index now reports
44 contextual edges at 17 sites, up from 42 at 15. In isolation all 108
open indirect calls remain open. Of these, 102 have a common pointer
load offset and 102 have tentative setup, with 97 in both groups.
32 tentative callback inputs now have string literals.

On the stripped build, trace from `0x1000008d4` to recover the callback
that the caller saved and reloaded. The generic wrapper at `0x100000934`
stays open. With this caller, the release build prints the following.

```c
bits32 sub_100000934() {
    bits32 result = sub_1000009b4(12, 45); /* inferred 0x100000948 */
    return result + 1;
}
```

At `0x10002f544` the target remains unknown. UDA shows the possible
six-byte argument as `"Custom"` and keeps the ellipsis. The next five
bytes in the file belong to an adjacent string.

The 240-case IDA 9.4 comparison retained its aggregate surface metrics.
It has no remaining indirect calls in the rendered corpus. Separate
[dispatch tests](../crates/uda-analysis/tests/flow/dispatch.rs) exercise
callback disagreements, returned pointers, stack lifetime, record
forwarding, joined setup and string bounds.

## Call signatures and stack storage

See the [before-and-after listings and call addresses](quality/caller-storage-audit.md).
Both builds retained all previously typed entries, call targets and
observed argument registers across 585 candidates each.

| Build | Typed SSA | Partial SSA | Register listings | Incomplete calls |
| --- | ---: | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-refinement.json) | 262 → 270 | 289 → 281 | 34 | 485 → 459 |
| [Named](quality/ledger-refinement.json) | 293 → 302 | 260 → 251 | 32 | 334 → 334 |

On the stripped build, 26 newly bounded calls agree with the named build.
They share one destination. The analysis added 29 caller-width hints and
withdrew 62 from observed arguments after checking additional paths.
Of the 281 remaining partial bodies, 201 have incomplete calls.

The stripped build now displays local storage views in 76 functions.
35 of those retain an explicit frame. Six fewer functions require explicit
frames overall, down from 194 to 188. Neither a storage view nor a typed
body proves the original source types.

The 240-case comparison against IDA Professional 9.4 showed unchanged
aggregate surface metrics on both architectures. The UDA interpreter
passed 108,480 return checks and 21,696 memory checks. The new ARM64
fixtures separately exercise caller disagreement, branch-crossing setup,
tail releases, terminal pointer stores and overlapping local accesses.

## ARM64 stack recovery

The [address audit](quality/stack-audit.md) shows a before-and-after
listing and every changed classification. Both ledger builds have 585
entries. The same renderer criteria were used throughout.

| Build | Typed SSA | Partial SSA | Register listings |
| --- | ---: | ---: | ---: |
| [Stripped](quality/ledger-stripped-regions.json) | 205 → 262 | 346 → 289 | 34 → 34 |
| [Named](quality/ledger-regions.json) | 227 → 293 | 326 → 260 | 32 → 32 |

All previously typed entries stayed typed. All recorded call metadata
matched across the 2,464 stripped and 2,407 named calls. The stripped build
still has 485 incomplete calls. Of its 289 partial bodies, 205 contain at
least one such call. Function signatures can still include unknown types.

Explicit frames fell from 263 to 194 on the stripped build. Twelve of those
69 bodies still have other reasons to stay partial. With the frame removed,
five more functions report unproven preserved registers. The number of
functions with any warning rose from 278 to 280.

The 240-case comparison with IDA Professional 9.4 retained the previous
surface metrics on both architectures. UDA passed 108,480 return checks
and 21,696 memory checks on the source corpus. That corpus did not show
the ledger improvement. Additional ARM64 tests in
`crates/uda-analysis/tests/flow/locals.rs` exercise both frame layouts,
a callee modifying caller storage, path-dependent bounds, malformed
restores and trapping paths. The ledger measures coverage. It has no
per-function semantic oracle.

## Expressions, locals and types

Open the [ARM64 comparison](quality/aarch64-apple-darwin-expressions.html)
or [x86-64 comparison](quality/x86_64-linux-android-expressions.html).
Both show version 4 of the source corpus, the preceding UDA release build,
the updated UDA and IDA Professional 9.4. At O2, `nested_fold` went from
30 declarations to six on both architectures. IDA used eight. In
`split_return`, UDA went from 15 to three. IDA used two on ARM64 and ten
on x86-64.

| Across 240 compiled cases | Previous UDA | Current UDA | IDA 9.4 |
| --- | ---: | ---: | ---: |
| Local declarations | 623 | 272 | 376 |
| Estimated single-use locals | 142 | 52 | 122 |
| Explicit casts | 336 | 216 | 551 |
| Gotos | 0 | 0 | 3 |

41 listings had fewer declarations and none had more. These syntax counts
measure output size. Reusing a variable can obscure meaning, and a cast can
be necessary. The counts alone cannot establish a quality ranking.

The [ARM64 scores](quality/aarch64-apple-darwin-expressions.json) and
[x86-64 scores](quality/x86_64-linux-android-expressions.json) include
108,480 SSA return checks and 21,696 memory checks. The separate
[listing check](../crates/uda-analysis/benchmarks/listings.rs) exercised
14,464 printed results for `nested_fold`, `split_return`, `conditional_sum`
and `recurrence`. It compiles those fixed integer listings as host C++,
providing exact-width aliases and translating parallel copies to tuples.
The tests use 452 input pairs per build. They exclude arbitrary binaries,
IDA listings and other pseudocode. The printed checks reuse the same
input pairs as the SSA tests.

On the 585-function [stripped ledger](quality/ledger-stripped-expressions.json)
the renderer classifications stayed at 205 typed, 346 partial and 34 register
listings. The [named ledger](quality/ledger-expressions.json) retained 227,
326 and 32 respectively. The stripped run changed 74 signature lines and
reduced goto statements from 7,879 to 7,575. The inferred signatures lack
source-level verification. All 2,464 stripped and 2,407 named call sites
retained their destinations and observed inputs. Incomplete calls held at
485 stripped and 334 named.

## Locals and partial pseudocode

Open the version 4 [ARM64](quality/aarch64-apple-darwin-v4.html) or
[x86-64](quality/x86_64-linux-android-v4.html) comparison. Select
`cpp_bytes` at O0 to inspect the spilled local pointer. At O2 UDA extracts
the bytes from a single definition. Select `across_call` to compare a
value kept live through a call and two different exits.

| 585 functions per image | Named before | Named now | Stripped before | Stripped now |
| --- | ---: | ---: | ---: | ---: |
| Typed SSA | 225 | 227 | 203 | 205 |
| Partial SSA | 282 | 326 | 284 | 346 |
| Register listings | 78 | 32 | 98 | 34 |
| Incomplete calls | 334 | 334 | 485 | 485 |

Each function was compared by entry address on the same [named](quality/ledger-locals.json)
and [stripped](quality/ledger-stripped-locals.json) ledger images. All 203
previously typed stripped functions remained typed. Two more qualified.
64 register listings became partial pseudocode. The remaining 34 fallbacks
comprise 27 graph warnings and seven unknown inputs. The 2,464 stripped
and 2,407 named calls retained their targets and observed register inputs.
None moved from complete to partial.

The extra pseudocode includes unresolved values. The stripped run shows
263 explicit frames, up from 221. Gotos rose from 7,304 to 7,879. All
575 additional gotos came from the 64 newly printable functions. See
[the recovery tests](../crates/uda-analysis/tests/flow/locals.rs) for
branch-specific clobbers, overlapping writes and pointer escapes.

### Version 4 comparison

The [ARM64 scores](quality/aarch64-apple-darwin-v4.json) and
[x86-64 scores](quality/x86_64-linux-android-v4.json) cover 240 compiled
cases. All produced typed SSA without warnings. The interpreter matched
108,480 returns and 21,696 memory checks. This measures the intermediate
representation against source behaviour. The IDA comparison measures
the appearance of the listings.

| Listing measure | Previous UDA | Current UDA | IDA 9.4 |
| --- | ---: | ---: | ---: |
| Local declarations | 591 | 623 | 376 |
| Estimated single-use locals | 133 | 142 | 122 |
| Explicit casts | 476 | 336 | 551 |
| Gotos | 0 | 0 | 3 |

The earlier build sometimes uses registers without declaring locals.
The larger temporary count also reflects real readability gaps. For
`nested_fold` at O2 on both targets UDA emits 30 locals and IDA emits
eight. This is a useful case for testing expression simplification.

## Signature and control flow recovery

We matched each call by owner, instruction address and destination on two
builds of the [ledger fixture](../crates/uda-analysis/examples/ledger.rs).
Each contains 585 functions. The [named](quality/ledger-recovery.json)
and [stripped](quality/ledger-stripped-recovery.json) reports include the
new control flow counters from `diagnostics --decompile --json`.

| Measure | Named before | Named after | Stripped before | Stripped after |
| --- | ---: | ---: | ---: | ---: |
| Incomplete calls | 422 | 334 | 597 | 485 |
| Functions containing a goto | 220 | 215 | 227 | 222 |
| Goto statements | 13,172 | 7,288 | 13,379 | 7,304 |
| Structured loops | 201 | 211 | 197 | 207 |
| Explicit continues | 0 | 7 | 0 | 7 |

All 2,407 named sites and 2,464 stripped sites retained their observed
register arguments. Three named and 20 stripped calls gained observed
registers. No complete call became partial. Of the 485 remaining stripped
sites, 222 inherit uncertainty, 154 have incomplete callee reads, 108 have
unknown destinations and one has a variable argument count. The stripped
sample still has 203 typed bodies, 284 partial bodies and 98 register
listings. No function gained goto statements. Most of the reduction comes
from using the next block as a fallthrough. Five more functions in each
build now have no goto statements.

The [control flow tests](../crates/uda-analysis/src/structure/tests.rs)
include 96 deterministic graphs with branches, switches and cycles. On
macOS they compile only the generated test listings and compare 32 runs
per graph against an independent walk capped at 40 steps. All 3,072 path
checks passed. The [signature tests](../crates/uda-analysis/tests/flow/recovery.rs)
cover deep and recursive forwarding, result copies, format widths, and
ten-argument calls across branches and a nested call.

Fresh [ARM64](quality/aarch64-apple-darwin-recovery.html) and
[x86-64](quality/x86_64-linux-android-recovery.html) comparisons against
IDA 9.4 retained the same UDA syntax totals as the preceding build.
The [ARM64 results](quality/aarch64-apple-darwin-recovery.json) and
[x86-64 results](quality/x86_64-linux-android-recovery.json) include
79,552 successful return checks and 14,464 successful memory checks.
Those smaller fixtures already had complete calls and no UDA gotos.

## Side-by-side comparison

The following comparison records the earlier memory changes.
Open the standalone [ARM64 report](quality/aarch64-apple-darwin-v3.html)
or [x86-64 report](quality/x86_64-linux-android-v3.html) in a browser.
Both contain UDA, the previous UDA build and the local IDA Professional 9.4
batch output for the same files. Select O0 and `record_update` to compare
store forwarding. Select `threshold` to see an eliminated return temporary.

| Across 176 function instances | Previous UDA | Current UDA | IDA |
| --- | ---: | ---: | ---: |
| Local declarations | 284 | 224 | 209 |
| Estimated single-use locals | 85 | 31 | 95 |
| Explicit casts | 152 | 148 | 218 |
| Gotos | 0 | 0 | 3 |
| Explicit indirect calls | 0 | 0 | 0 |

Across the [ARM64](quality/aarch64-apple-darwin-v3.json) and
[x86-64](quality/x86_64-linux-android-v3.json) builds, 42 listings used
fewer locals and none used more. The ARM64 listings used 82 locals against
91 in IDA. The x86-64 listings used 142 against 118. These are [syntax
counts](../crates/uda-analysis/benchmarks/metrics.rs), sensitive to the
printer's types, parameter choices and declaration style. Single-use counts
estimate a single assignment and a single read. A temporary may be necessary
to preserve order. The corpus has no unresolved calls and cannot measure
how often UDA recovers indirect targets in real programs.

All 176 instances produced typed SSA without warnings. UDA's SSA matched
79,552 return values and 14,464 memory checks. This validates the UDA
intermediate representation only. The harness does not run IDA pseudocode
or execute either printer's text. A lower count alone establishes no
correctness or overall quality ranking.

### Reproduce a comparison

Run the example with a trusted local IDA batch executable. The report
works offline. Omit `--ida` to run with UDA alone. If you saved a trusted
UDA CLI before changing the backend, append `--baseline-uda /path/to/uda`
to include its listings. Both optional paths are executable programs.

```sh
cargo run --locked -p uda-analysis --example quality -- \
  --target aarch64-apple-darwin \
  --ida "/Applications/IDA Professional 9.4.app/Contents/MacOS/idat" \
  --report target/comparison.html --listings target/listings.json \
  > target/quality.json
```

The runner creates a fresh binary per level, records its SHA-256 and
matches each comparator's functions by address. Missing or duplicate IDA
matches fail the run. Use `x86_64-linux-android` for the ELF comparison.

### Memory regression checks

On the 585-function [stripped ledger](quality/ledger-stripped-memory.json),
32 SSA bodies reused 134 reads. Seven came from same-block stores, one
from an earlier same-block read and 126 through block entries. The
[named build](quality/ledger-memory.json) reused 135. These are static
counts. The stripped run retained 203 fully typed bodies and 597 partial
calls. Signature coverage was unchanged.

The [ARM64 tests](../crates/uda-analysis/tests/flow/memory.rs) exercise
aliasing, narrow stores, loops, partial overlaps, barriers and callees
across 960 executions. Additional cases keep unknown calls and conditional
reads explicit. The [x86-64 test](../crates/uda-analysis/tests/analysis.rs)
checks a truncated store and an overlapping write independently.

## Run the checks

Run from the workspace root. The first command runs the regression test on
the host. The second prints the measurements as JSON. The optional third
command also runs the installed IDA batch executable on each generated binary.

```sh
cargo test --locked -p uda-analysis --test quality
cargo run --locked -p uda-analysis --example quality
cargo run --locked -p uda-analysis --example quality -- --ida "/Applications/IDA Professional 9.4.app/Contents/MacOS/idat"
```

For the cross-target ELF run append `--target x86_64-linux-android` after
the argument separator. The target's Rust standard library must be installed.
Version 4 requires clang++ for two freestanding C++ inputs.
The host macOS build uses the system linker. ELF builds use rust-lld from
the Rust toolchain. Temporary compiler and reference outputs are discarded.
IDA is optional and has no role in the UDA backend. The comparator uses
[Hex-Rays batch mode](https://docs.hex-rays.com/9.1/user-guide/decompiler/batch)
with database saving disabled. It only processes the generated fixtures.

The fixture compiler disables debug assertions at all levels. The x86-64
fixtures target LZCNT and BMI1. The harness reads those files as data and
runs the source reference functions on the host.

## What the benchmark measures

Version 4 has 28 [Rust functions](../crates/uda-analysis/benchmarks/corpus.rs)
and two [C++ functions](../crates/uda-analysis/benchmarks/locals.cpp) with
the C calling convention. The runner builds all 30 at optimisation levels
0 through 3. C++ cases have independent Rust reference implementations. Each function receives a grid of
196 boundary pairs plus 256 deterministic full-width pairs. The
[test interpreter](../crates/uda-analysis/benchmarks/interpreter.rs) evaluates
the optimized SSA, including simultaneous phi assignments and nested calls.
It compares 32-bit results or the full 64-bit results of the four record
functions and the final contents of a synthetic memory buffer against the
source. Stack scratch space is excluded. The six pointer fixtures supply
the memory count. No code from
the inspected binary is executed.

The test fails on missing SSA, a fallback renderer, incorrect call edges,
unknown parameter types, unexpected warnings, selected type mismatches,
a missing case label in `choose`, loss of the structured loop in
`recurrence`, or a result or memory mismatch. The typed output uses machine widths.
A predicate with a proven range of zero or one may display as a Boolean
even when its source return type is an integer. Source-level types, original
names, observable ordering of writes and the semantics of the final printed
text are outside the scope of the interpreter. The separate listing
check above tests four functions directly.

## Inspect the analysis

Run the [ledger example](reference.md#decompile-and-follow-calls) first.

```sh
target/release/uda target/ledger decompile total --ssa --blocks
target/release/uda target/ledger trace total --to adjust --arguments
target/release/uda target/ledger diagnostics --decompile
target/release/uda target/ledger --json diagnostics --decompile
```

The [SSA builder](../crates/uda-analysis/src/ssa/mod.rs) assigns each write
a unique definition. A phi lists one incoming definition per predecessor.
A missing predecessor address denotes the initial external entry into the
function. The printer lowers phis to parallel assignments. Synthetic
`edge_` labels represent copies on a specific control-flow edge and have
no machine address. JSON IDs index the per-function `ssa.values` array.

The pass folds constants and trivial copies and removes unused pure
definitions. It retains calls and external stores. [Memory SSA](decompiler.md#memory-ssa-and-expression-recovery)
can replace exact ordinary reads. Fixed stack slots
can become locals when their ranges, addresses and incoming offsets agree.
Across calls, ARM64 also supports multi-block callers with compatible
frame layouts and verified register-only or stack-independent read-only callees. A separate check handles one
bounded result buffer. Aliasing outside fixed ranges remains conservative. The builder limits
graphs to 512 blocks and 2,048 instructions and caps merge processing.
Larger or incomplete functions can fall back to expressions or register text.

Argument analysis stops collecting incoming register reads along a path at
an opaque instruction without a register summary. Calls can expose useful partial reads even through
wrappers. The CLI marks incomplete argument lists with an ellipsis and
the JSON call report sets `partial`. A null argument list means no reliable
list is available. Partial prototypes cannot justify eliminating assignments.

## Objects and cross-function types

The [stripped report](quality/ledger-stripped-objects.json) and
[named report](quality/ledger-objects.json) cover the same 585 ARM64 ledger
functions as the previous dispatch run.

| Measure | Stripped | Named |
| --- | ---: | ---: |
| Bodies with an inferred SSA record | 63 | 63 |
| Listings with a visible field access | 31 | 35 |
| Fully typed bodies | 203 | 225 |
| Partial call sites | 597 | 422 |

A record can appear on a parameter or return without a field access in the
wrapper. A fallback listing may also lack fields present in the SSA.
The last two rows are unchanged. These are coverage counts. The true
source layouts of these 585 functions have not been independently verified.

### Reproduce the object test on macOS

```sh
clang++ -arch arm64 -O2 -dynamiclib -fno-rtti -fno-exceptions \
  crates/uda-analysis/tests/fixtures/objects.cpp -o target/objects.dylib
cargo run --locked -p uda -- target/objects.dylib trace _run --depth 6 --to Item::score --code
cargo run --locked -p uda -- target/objects.dylib decompile _sum --json
cargo test --locked -p uda-analysis --test flow objects::
```

In the [worked trace](quality/objects-example.txt), `_create` returns an
`Item *` and `_evaluate` forwards both the receiver and the multiplier.
The generic `_evaluate` keeps the target open. On the same compiled fixture,
IDA Professional 9.4 also reported an `Item *` factory and a typed receiver
for `Item::score`. Its batch listing inferred only one parameter on
`evaluate`. The [source](../crates/uda-analysis/tests/fixtures/objects.cpp)
defines two. This is one comparison between a generic listing and a trace
with caller evidence. It cannot establish overall parity.

The [regression tests](../crates/uda-analysis/tests/flow/objects.rs) cover
both Mach-O fixup formats and repeat dispatch after stripping local symbols.
An SSA interpreter checks 64 virtual results and 320 record operations,
including readback after a write. Negative cases include replaced tables,
conflicting layouts, mixed return paths and namespace-qualified callbacks.
The compiler and strip utility operate on test fixtures only. The analysis
itself is implemented in Rust.

## Indirect calls and virtual dispatch

On both the [stripped](quality/ledger-stripped-dispatch.json) and
[named](quality/ledger-dispatch.json) ARM64 ledger builds, supplemental
indexing found **42 additional call or tail-transfer edges at 15 distinct
instructions**. Each edge identifies one possible implementation for a
particular set of caller inputs. Several implementations can share a slot.
The shared index budget was sufficient for this sample.

The generic counts remain 597 partial calls on the stripped binary and
422 on the named binary. Contextual edges have a different denominator
and include indirect jumps. Subtracting them from the generic totals
would overstate signature recovery.

### Reproduce the two-receiver example

```sh
cc -arch arm64 -O2 -dynamiclib -fno-rtti -Wl,-fixup_chains \
  crates/uda-analysis/tests/fixtures/virtual.cpp -o target/virtual.dylib
target/release/uda target/virtual.dylib trace _both --depth 6
target/release/uda target/virtual.dylib trace _both --to Box::second --depth 6 --arguments
cargo test --locked -p uda-analysis --test flow dispatch::
```

The [compiled C++ fixture](../crates/uda-analysis/tests/fixtures/virtual.cpp)
passes two different objects through one wrapper. The [filtered trace](quality/dispatch-example.txt)
keeps the call passing the selected receiver. The generic view keeps the
destination unknown and identifies slot 1 at byte offset 8. The original
linker names remain usable when demangled names are ambiguous.

The [tests](../crates/uda-analysis/tests/flow/dispatch.rs) reconstruct the
two table loads in synthetic memory and interpret the recovered SSA for
66 inputs, two receiver types and two linker formats. All 264 results
matched the source arithmetic. The tests also cover reverse lookups,
a bound slot, conflicting callback signatures and generic views after
specialized queries. The installed IDA Professional 9.4 batch decompiler
showed the same byte offset in the generic function. It identified both
method names and rendered the indirect call with one argument. UDA's
receiver-specific trace recovered the forwarded integer as well. This
example does not measure overall parity.

## Recovering call arguments

We compared the [stripped report](quality/ledger-stripped-calls.json)
and [named report](quality/ledger-calls.json) with the
[previous run](#return-values-and-stack-locals) on the same 585 ARM64
ledger functions. We matched each call by caller, instruction address
and destination, including unknown destinations. All 2,464 stripped sites
and 2,407 named sites matched across versions. None lost an observed
argument or moved from complete to partial.

| Measure | Named before | Named now | Stripped before | Stripped now |
| --- | ---: | ---: | ---: | ---: |
| Incomplete call sites | 571 | 422 | 1,295 | 597 |
| Calls with known prototypes | 683 | 740 | 344 | 401 |
| Calls inferred for this invocation only | 0 | 58 | 0 | 210 |
| Typed SSA | 216 | 225 | 141 | 203 |
| Partial SSA | 275 | 282 | 342 | 284 |
| Register output | 94 | 78 | 102 | 98 |
| Functions with warnings | 221 | 193 | 397 | 264 |

Of the 698 stripped calls that gained a complete integer argument list,
488 came from improved runtime and library recognition and propagation
through wrappers. Another 203 had all possible additional register inputs
clobbered on every incoming path. Seven used Darwin commands or flags
that require no extra argument. These last 210 decisions apply at one
call site each. They leave the callee's general declaration unchanged.

| Remaining cause | Stripped sites |
| --- | ---: |
| Uncertainty forwarded from a callee | 334 |
| Incomplete reads in the callee | 154 |
| Unknown callback destination | 108 |
| Variable argument count | 1 |

Of the 597 partial sites, 452 retain observed register reads. Another 98
show tentative callback setup. A question mark keeps these assignments
distinct from confirmed reads. The stripped build gained 62 typed bodies
from partial SSA and four partial bodies from register listings. The named
build gained nine and 16 respectively. No body moved down a category.
These counts measure coverage under the supported integer calling conventions.
They do not verify every call's parameter types, stack layout or behaviour.

### Thread-local fixture

Run `cargo test --locked -p uda-analysis --test flow signatures::` on macOS.
The [tests](../crates/uda-analysis/tests/flow/signatures.rs) compile
[the same source](../crates/uda-analysis/tests/fixtures/thread_local.c)
as C and C++ at `-O0` and `-O2`. A synthetic thread supplies two counter values
for 64 argument pairs in each build. All 512 checks matched the source.
The interpreter models the lookup and never executes code from the input.
Other fixtures cover clobbering on one path, register rewrites, ambiguous
stack stores, opaque instructions, conflicting widths and unknown callbacks.

On the same optimised C library, IDA Professional 9.4 batch output showed
no parameters for `lookup` and flagged three possibly undefined values.
[UDA's trace](quality/calls-example.txt) recovered both integer inputs
and the lookup's pointer result. The indirect destination remains unknown.
This comparison covers one compiler pattern. The separate 160-body
[version 2 corpus](#version-2-results) is the broader regression check.

## Return values and stack locals

The same 585 addresses were checked before and after this change in each
ARM64 ledger build. Compare the [named report](quality/ledger-results.json)
and [stripped report](quality/ledger-stripped-results.json) with the
[previous measurements](#instruction-coverage-and-control-flow).

| Measure | Named before | Named now | Stripped before | Stripped now |
| --- | ---: | ---: | ---: | ---: |
| Typed SSA | 194 | 216 | 129 | 141 |
| Partial SSA | 244 | 275 | 308 | 342 |
| Register output | 147 | 94 | 148 | 102 |
| Partial call sites | 623 | 571 | 1,297 | 1,295 |
| Explicit frames | 191 | 221 | 190 | 217 |
| Functions with warnings | 251 | 221 | 404 | 397 |

In the stripped build, 12 register listings became typed SSA and 34 became
partial SSA. No function moved down a category. The remaining 102 register
listings break down into 50 with unknown SSA inputs, 44 with graph warnings
and eight with unresolved stack accesses.

In the named build, 22 register listings became typed SSA and 31 became
partial SSA. One partial body became typed. One typed body,
`object::read::archive::parse_sysv_extended_name` at `0x100023478`, became
partial. It now returns two words and exposes an uncertain `unknown_entry_x8`
on one path. The old output omitted the second word.

Rendering more bodies still leaves 217 explicit frames in the stripped
build. Of the 1,295 partial calls, 941 inherit uncertainty from a callee.
Coverage counts describe the renderer selected for each function. They
cannot establish that the signatures or recovered program are correct.

### Compiled record checks

The [record fixture](../crates/uda-analysis/tests/fixtures/records.c) builds
as both C and C++ at `-O0` and `-O2` on ARM64 macOS. The
[tests](../crates/uda-analysis/tests/flow/results.rs) interpret the recovered
SSA across function boundaries and compare three results for each of 100
input pairs in each build. All 1,200 comparisons passed. See the
[unoptimised output](quality/results-example.txt) for a two-word result,
a three-word buffer and a branch-dependent local that survives a call.

On the optimised fixture, both UDA and the installed IDA Professional 9.4
displayed the record storage as three 64-bit elements. IDA flagged a possibly
undefined value in the two-word consumer. UDA showed both words from one
call. This comparison concerns one compiler example. It does not measure
overall accuracy. The separate [version 2 comparison](#version-2-results)
reproduced both saved reports, including 72,320 return checks and 7,232
memory checks in UDA.

## Instruction coverage and control flow

We ran both releases on the same 585 function addresses in each ARM64
ledger binary. The [named report](quality/ledger-instructions.json) and
[stripped report](quality/ledger-stripped-instructions.json) include
example addresses for the remaining problems. The preceding reports are
[here for named](quality/ledger-partial.json) and
[here for stripped](quality/ledger-stripped-partial.json).

| Measure | Named before | Named now | Stripped before | Stripped now |
| --- | ---: | ---: | ---: | ---: |
| Typed SSA | 146 | 194 | 99 | 129 |
| Partial SSA | 164 | 244 | 211 | 308 |
| Register output | 275 | 147 | 275 | 148 |
| Instruction visits | 50,595 | 50,653 | 50,867 | 50,925 |
| Visits left as assembly | 1,229 | 0 | 1,231 | 0 |
| Recovered jump tables | 7 | 10 | 7 | 10 |
| Case entries including duplicates | 351 | 635 | 351 | 635 |
| Unresolved indirect jumps | 30 | 27 | 30 | 27 |
| Incomplete graphs | 85 | 83 | 98 | 96 |
| Partial call sites | 698 | 623 | 1,371 | 1,297 |
| Functions with warnings | 327 | 251 | 443 | 404 |

Matching by address, 24 stripped functions moved from register output to
typed SSA and 103 to partial SSA. Six more moved from partial to typed.
No function moved down a category in either build. Of the 148 remaining
stripped register listings, 91 have unknown SSA inputs, 47 have graph
warnings and 10 have unresolved stack accesses. The stripped scan still
has 127 indirect call sites. Zero opaque visits applies only to instructions
reached by the graph walker on these files. A partial body may still contain
uncertain parameters, explicit stack accesses or machine-level intrinsics.

The [ARM64 tests](../crates/uda-analysis/tests/flow/coverage.rs) evaluate
arithmetic boundaries, all 14 conditional predicates, saved flags, vector
lanes, paired loads, atomic results and writes. Ordered access tests check
single-thread effects and ordering labels. They do not simulate concurrent
threads. [Dispatch tests](../crates/uda-analysis/tests/flow.rs) check the
exact case mapping, default, shared continuation and repeated targets,
including negative offsets and branches into an unguarded path.

The two version 2 comparisons with the installed IDA 9.4 reproduced the
[ARM64](quality/aarch64-apple-darwin-v2.json) and
[x86-64](quality/x86_64-linux-android-v2.json) reports. Across the 160
function builds, UDA passed 72,320 return and 7,232 memory comparisons
against Rust source. IDA supplies a separate structural comparison. For
example, both tools kept the atomic add, barrier and load in order in
`_counter`. IDA inferred an atomic pointer type and a vector element type
in `_vector`. UDA still uses access widths for both pointers.

Reproduce the [sample pseudocode](quality/instructions-example.txt) on macOS
with the [signed dispatch](../crates/uda-analysis/tests/fixtures/signed_dispatch.s)
and [instruction fixtures](../crates/uda-analysis/tests/fixtures/coverage.s).

```sh
cargo test --locked -p uda-analysis --test flow
cargo build --release --locked -p uda
cc -arch arm64 -dynamiclib crates/uda-analysis/tests/fixtures/signed_dispatch.s -o target/signed.dylib
cc -arch arm64 -dynamiclib crates/uda-analysis/tests/fixtures/coverage.s -o target/coverage.dylib
target/release/uda target/signed.dylib decompile _select_item
target/release/uda target/coverage.dylib decompile _counter
target/release/uda target/coverage.dylib decompile _vector
```

## Partial decompilation and signature recovery

The release comparison used the same two 585-candidate files as the
previous run. The [named report](quality/ledger-partial.json) and
[stripped report](quality/ledger-stripped-partial.json) include counts
and example addresses by failure category.

| Measure | Named before | Named now | Stripped before | Stripped now |
| --- | ---: | ---: | ---: | ---: |
| Typed SSA | 109 | 146 | 93 | 99 |
| Partial SSA | 0 | 164 | 0 | 211 |
| Register output | 476 | 275 | 492 | 275 |
| Partial call sites | 922 | 698 | 1,487 | 1,371 |
| Functions with warnings | 393 | 327 | 454 | 443 |
| Incomplete graphs | 85 | 85 | 98 | 98 |

Matching by address, every previously typed body stayed in the typed
category. Of 217 stripped functions that moved off register output, six
now use the regular SSA renderer and 211 use partial SSA. Of those 211,
113 still show explicit frame memory. A renderer count says nothing about
how many source types are correct. An unresolved callback can still count
as a graph warning while the surrounding code is readable.

The stripped file had 539 call sites with repeated setup widths for at
least one observed parameter and nine with consistent result uses. No
extra unproven register met the stricter repeated-setup criterion on this
sample. The synthetic cases below cover that path. Of 1,371 partial sites,
931 inherited uncertainty through forwarding, 267 had incomplete callee
reads, 127 had indirect targets, 38 had unknown imports and eight were
variadic. The partial-reason counts use one category per site.

Use the ledger commands below to repeat the scans. For the new fixtures
on macOS, run the following from the workspace root.

```sh
cargo test --locked -p uda-analysis --test apple_calls --test flow
cc -arch arm64 -dynamiclib crates/uda-analysis/tests/fixtures/format_calls.s -o target/messages.dylib
cc -arch arm64 -dynamiclib crates/uda-analysis/tests/fixtures/signatures.s -o target/signatures.dylib
target/release/uda target/messages.dylib decompile _show_messages
target/release/uda target/signatures.dylib decompile _with_stack
target/release/uda target/signatures.dylib trace _first --to _partial --arguments
```

The [format example](quality/partial-messages.txt) checks both paths to a
shared call, a conditional third format and the source of each stack
argument. A separate test changes an uncertain register on each incoming
edge. The [signature examples](quality/partial-signatures.txt) cover
corroborated setup, a callback, a ten-argument function and a variadic
import. The interpreter checked 258 inputs to the ten-argument wrapper.
Adding the ninth value and subtracting the tenth makes slot order observable.
Negative tests cover inconsistent callers, missing stores, gaps, clobbered
inputs and overlapping saves.

On these generated libraries UDA and the installed IDA Professional 9.4
both showed all three strings, the two stack arguments 42 and 73 in order,
and the value passed to `printf`. IDA used a merged format variable. UDA
printed the shared call on each incoming path and kept an ellipsis on the
variadic call. This comparison checks selected features of the text.
The separate two-target version 2 benchmark reproduced both saved reports.

## Previous signature and control-flow run

We ran two earlier releases on the same linked ARM64
ledger program and a stripped copy. Both files retained 585 candidate
starts. The previous release gave the same totals in both runs. The
[named](quality/ledger-flow.json) and [stripped](quality/ledger-stripped-flow.json)
reports include examples of the remaining failures.

| Measure | Before, either file | After, named | After, stripped |
| --- | ---: | ---: | ---: |
| Incomplete graphs | 248 | 85 | 98 |
| Partial call sites | 1,684 | 922 | 1,487 |
| Typed SSA bodies | 51 | 109 | 93 |
| Register bodies | 534 | 476 | 492 |
| Functions with any warning | 515 | 393 | 454 |
| Instruction visits | 48,713 | 50,595 | 50,867 |
| Instructions left as assembly | 1,316 | 1,318 | 1,320 |

Each run now recovers seven tables with 351 entries, counting repeated
destinations. UDA marked 322 calls as non-returning with symbols and 190
without. Structural inference accounted for 29 and 160 of those respectively.
Stripping preserved import records. Removing local names particularly affects
Rust runtime signatures.

These are coverage counts. The set of visited instructions changed as
new paths became reachable. Partial calls now also include unresolved
indirect calls and direct calls where the body or analysis budget was
unavailable. Variadic arguments can remain unknown even with a known
prototype. A graph with no warnings can still contain an incorrect edge.

To measure the installed build on Apple silicon, run the following
from the workspace root.

```sh
cargo build --workspace --release --locked
rustc --edition 2024 -C opt-level=2 crates/uda-analysis/examples/ledger.rs -o target/ledger
strip -o target/ledger-no-symbols target/ledger
target/release/uda target/ledger diagnostics --decompile --json
target/release/uda target/ledger-no-symbols diagnostics --decompile --json
cargo test --locked -p uda-analysis --test flow
cc -arch arm64 -dynamiclib crates/uda-analysis/tests/fixtures/flow.s -o target/flow.dylib
target/release/uda target/flow.dylib decompile _select_item
target/release/uda target/flow.dylib trace _checked_length --to strlen --arguments
```

The [flow tests](../crates/uda-analysis/tests/flow.rs) check 1,036 dispatch
results across four table variants, including wraparound. They also test
invalid destinations, alternate paths around guards, clobbered registers,
non-returning wrappers and ambiguous cases. On the generated library,
UDA and IDA Professional 9.4 both grouped cases 2 and 4, kept cases 3 and
5 and the default, and showed the null path ending at `abort`. See the
[UDA output](quality/flow-example.txt) and [typed trace](quality/flow-trace.txt).
This is a manual comparison of those functions. Rerunning the version 2
corpus on both targets reproduced the two saved reports below.

## Version 2 results

We compiled 20 Rust functions at four optimisation levels for each of two
architectures using rustc 1.98.1. The [ARM64 Mach-O](quality/aarch64-apple-darwin-v2.json)
and [x86-64 ELF](quality/x86_64-linux-android-v2.json) reports cover 160
function instances. All 160 used typed SSA with zero warnings. The
interpreter matched 72,320 return values and 7,232 memory checks on the
pointer fixtures. New cases include rotation, bit reversal and insertion,
zero counts, variable shifts, signed shifts, a three-case match and a
loop with an inner branch.

The separate ARM64 instruction test runs 13 operations over 100 pairs
each, checking all 64 result bits. The [Apple call tests](../crates/uda-analysis/tests/apple_calls.rs)
assemble a local fixture to check the [printed argument lists](quality/format-calls.txt),
including the different arguments passed to one shared call. They also
check that unsupported conversions, overwritten registers, missing slots
and overlapping saves leave the original stores visible.

### Comparison with the installed IDA Professional 9.4

Both tools processed the same files. These are counts of bodies containing
selected text patterns. The comparison does not execute IDA output or check
the semantics of either tool's printed text. Different valid renderings
can change every count below.

| Printed feature | UDA | IDA |
| --- | ---: | ---: |
| Bodies | 160 | 160 |
| Two parameters | 160 | 160 |
| No goto | 160 | 157 |
| Loop | 10 | 10 |
| Switch | 8 | 5 |
| Pointer in parameter list | 16 | 8 |
| Boolean result | 8 | 4 |

### Historical coverage on the larger sample

We compared the pre-v2 and v2 builds on the same linked ARM64
[ledger program](../crates/uda-analysis/examples/ledger.rs), including the
Rust runtime. The [v2 scan](quality/ledger-coverage-v2.txt) covers
48,713 instruction visits across 585 candidates.

| Measure | Before v2 | Version 2 |
| --- | ---: | ---: |
| Typed SSA bodies | 39 | 51 |
| Register bodies | 546 | 534 |
| Instructions left as assembly | 1,758 | 1,316 |
| Functions with any warning | 534 | 515 |
| Incomplete graphs | 248 | 248 |
| Partial call sites | 1,726 | 1,684 |

The desktop counts a failed start or any graph warning once per function.
The CLI starts with named candidates, linker metadata and the entry point.
Desktop indexing may discover additional callees. Reason counts may overlap
when a function has several problems. A stop instruction can be intentional.
The fallback table assigns one primary reason to each body without typed
SSA. On this build, 248 had graph warnings, 187 had incomplete signatures
and 73 had unsupported instructions as their primary issue. These counts
describe coverage on this particular file. The small fixtures were used
during development and cannot establish accuracy on arbitrary programs.

## Historical version 1 run

Using rustc 1.98.1 on Apple silicon, the [ARM64 Mach-O report](quality/aarch64-apple-darwin.json)
and [x86-64 ELF report](quality/x86_64-linux-android.json) cover 96 compiled
function instances. UDA rendered all 96 using SSA. The interpreter matched
38,400 returned values and all 6,400 pointer-fixture memory checks.
The [sample call trace](quality/ledger-trace.txt) illustrates the output.

The installed IDA Professional 9.4 processed the same files. Both tools
printed 96 bodies, each with two parameters, and 93 without a goto.
UDA printed a pointer in 16 parameter lists and IDA in eight. These counts
use string matching on the expected output formats. IDA can express a
pointer use through a cast inside the body. We did not evaluate IDA's
semantics. The corpus was used during development, so these numbers cannot
establish comparative accuracy or generalize to arbitrary binaries.

The [broader scan](quality/ledger-coverage.txt) of the linked ARM64 ledger
program includes Rust runtime code. Of 585 candidates, 38 used the SSA
renderer and 547 used register text. The earlier pass had used SSA on 57.
Propagating uncertain signatures through wrappers prevented simplifying 19
additional bodies with insufficient evidence. Of 1,731 partial call sites,
1,403 retained some register evidence. These counts describe coverage only.
The next priority is validating more calling conventions and memory effects
on independently written programs.
