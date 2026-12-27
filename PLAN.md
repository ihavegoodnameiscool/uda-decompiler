# UDA roadmap

## Current priorities

- Improve nested control flow. The [paired comparison](benchmarks/README.md#why-the-lead-changes) shows the largest remaining gap on functions with multiple branches.
- Resolve the two [utf8proc export failures](benchmarks/loop28/README.md#exact-graph-matches) and the [i686 call-count discrepancy](benchmarks/loop28/README.md#independent-checks).
- Check type recovery against known source and track regressions in [Ledger readability](docs/quality.md#recovering-register-listings-and-simplifying-expressions). Keep future first runs separate from replays.

## Earlier planning notes

The counts below refer to earlier builds. See the [benchmark index](benchmarks/README.md) for the later comparisons.

### After the Ledger review

The [28-function review](docs/quality/ledger-28.csv) leaves 25 partial
listings. Next follow unavailable register values from each call through
merge inputs to the stores that consume them. Start with the repeated
x6 and x7 dependencies at 0x10000ffa4 and 0x1000309ec. Verify the
downstream reads before treating any payload as inactive. Keep the
three frame-only cases separate from the six with additional blockers.

### After expression and wrapper recovery

The [expression comparison](docs/quality.md) still shows 28 partial SSA
functions in Ledger and 185 in each mixed build. Next separate the 26
unresolved indirect sites in Ledger by receiver provenance, then trace
the 12 incomplete callee reads and nine forwarding dependencies back to
their first unknown input. Check new signatures independently against
source fixtures and track the newly closed cohort separately from the
existing agreement metric.

### Linked-image comparison

The [register review](docs/quality/registers-30.csv) leaves 28 of the
original 30 partial functions open. Next track register values through
tagged stores and check which fields each downstream consumer reads.
The [mixed benchmark](docs/quality.md) also exposes forwarding uncertainty
from virtual calls through wrappers. Keep receiver-specific evidence local
until all relevant callers agree.

The [control flow benchmark](docs/quality.md) leaves 13 parameter-count
differences. Keep the [17-function cohort](docs/quality/recursive-17.csv)
for review. Next investigate scratch-register and flag consumers, disputed
incoming stack words and switch tails with multiple external entries.

The first goal is to open a local program, understand its layout and read code
at a known virtual address without executing the program. Keep the analysis
library independent of the UI. Use the CLI as an integration test client.

The initial Rust desktop workspace is available in `uda-desktop`. It uses
the Rust libraries directly for code and data listings, references and
on-demand pseudocode. Bookmarks and analysis results live in memory.

1. **Static inspection** (implemented). Parse one linked ELF, PE or thin
   Mach-O image. Identify it by SHA-256. Expose sections, named symbols,
   entry point and bounded instruction listings for x86-64 and ARM64.
   Verify with byte fixtures, invalid inputs and a locally built Rust executable.
2. **Project storage**. Save comments, labels and bookmarks keyed by image
   digest and virtual address. Version the schema and test atomic save,
   migration, reopen and rejection of a different input.
3. **Static calls and pseudocode** (first backend implemented). The Rust
   engine builds reachable blocks, traces calls in either direction and
   recovers a subset of integer operations. See the [decompiler plan](docs/decompiler.md)
   for the verification corpus, limitations and remaining work.
4. **Type and source information**. Import debug names, lines and types.
   Track the origin of each fact so reanalysis preserves user corrections.
5. **Frontend boundary** (first integration implemented). The desktop
   indexes functions and references in the background and accepts interactive
   pseudocode requests. Add explicit pause and resume controls, persistent
   indexes and project edits through the library.
6. **Quality evaluation** (first corpus implemented). The [benchmark](docs/quality.md)
   checks optimized SSA against Rust source at four optimization levels.
   Add independently written programs, more compilers and ABIs, then expand
   the comparison to more complex types, aliasing and control flow.

Keep addresses distinct from file offsets. Never presume all bytes in a code
section are instructions. Preserve original bytes and report decoding stops.
Before supporting untrusted inputs at scale, add parser isolation, resource
budgets and malformed-file regression tests.

## Decompiler milestones

The [stripped ledger audit](docs/quality.md#register-lifetimes-and-frame-reuse)
has 520 full SSA bodies, 33 partial bodies and 32 register listings.
The [28-function comparison](docs/quality/lifetimes-28.csv) records
three improvements in each group. Of the 33 remaining partial bodies,
13 have neither open calls nor explicit frames, nine have frames only,
nine have open calls only and two have both. Next, track loop indices
through stack spills and prove bounds on the active run count. Separately
check when a discriminant makes a payload unobservable to all consumers.
Keep uncertain words visible when they can escape through memory.

The [expanded suite](docs/quality.md#generated-arm64-suite) adds 5,120 generated function builds and stripped copies. The
[nested record audit](docs/quality.md#nested-records-and-expression-recovery)
tracks expression changes separately from function completeness.
The [indexed record pass](docs/quality.md#indexed-records-and-c-receivers)
covers constant strides, three pointer hops and named const methods.
Next, follow receivers saved to memory and track array strides through
loop induction variables. Check secondary C++ base pointers against
known layouts and measure wrong targets as well as missed ones.

The [version 7 comparison](docs/quality.md#version-7-benchmark) covers
464 compiled cases, including 48 with runtime callbacks. The
[73-function audit](docs/quality/partial-73.csv) leaves 71 partial
bodies. After the call and memory pass, 45 have open calls.
The formatter at `0x100029230` has complete call inputs and an open
entry signature. Next, trace arguments through the other formatter at
`0x10002a09c`, where multiple possible inputs survive at the join.
Keep inferred bounds local to each invocation.

Earlier measurements follow. The [callback audit](docs/quality/indirect-sites.csv) tracks all 108 sites.
81 still have open arguments and 106 still have dynamic destinations.
The [89-function audit](docs/quality/partial-89.csv) records 33 recoveries.
Of the 56 remaining, 39 retain an explicit frame. Next, bound indexed
stack accesses through loops and model outlined helpers that return
flags or update registers outside the ordinary calling convention.
Keep exception cleanup edges separate from normal call fallthrough.

1. **Partial pseudocode (implemented).** Preserve supported code around
   uncertain direct calls and ARM64 register callbacks. Keep ambiguous
   stack memory explicit. Track unavailable registers by call address.
   Resolve the remaining seven unknown-input and 27 graph fallbacks.
2. **Signature inference (first pass implemented).** Combine caller and
   callee evidence, recover fixed ARM64 stack slots and distinguish
   variadic imports. Track stack inputs through joins and verified calls.
   Extend coverage to packed arguments and mixed register classes.
3. **Instruction effects and control flow (first pass implemented).**
   Lift selected ARM64 atomic, integer SIMD and conditional flag operations.
   Recover signed relative switch tables and local constant branches.
   Recover single-entry loops and shared switch continuations. Extend
   testing to floating-point code, mixed jump tables and loops with
   multiple distinct exits. Keep unproven destinations explicit.
4. **Returns and locals (first pass implemented).** Track two integer
   results, ARM64 output buffers, fixed locals across branches and simple
   arrays. Recover narrow reads inside fully initialized stack slots.
   Next, trace the unproven inputs at partial calls and distinguish
   caller-owned memory from private slots in more multi-block functions.
5. **Objects and types (first pass implemented).** ARM64 tracks constructor
   writes, receiver aliases, factory returns and argument layouts. Extend
   interprocedural constraints to stack arguments and mixed register classes.
6. **Memory SSA and expressions (second pass implemented).** Track exact
   byte ranges through branches and loops. Fold single-use field reads and
   reuse compatible locals with separate lifetimes. Check signedness and
   pointer evidence through conditional values. Execute the four generated
   loop listings alongside SSA. Use the [comparison reports](docs/quality.md#arm64-stack-recovery)
   to review new transformations. Extend testing to dynamic indices,
   partial writes, escaping stack storage and larger functions with callbacks.

For every milestone, rerun the [quality checks](docs/quality.md) and compare
the same named and stripped binaries. Track newly readable functions and
regressions by address. Check arguments, branch outcomes, call order and
memory effects against independently compiled fixtures. Use IDA for a
readability comparison. Treat source behaviour as the correctness check.
