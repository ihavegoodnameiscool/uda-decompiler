# UDA native decompiler

[First walkthrough](start.md) · [CLI examples](reference.md#decompile-and-follow-calls) · [Benchmark findings](../benchmarks/README.md) · [Quality history](quality.md)

## Partial SSA, paired writes and object results

The [SSA builder](../crates/uda-analysis/src/ssa/mod.rs) has a separate
ARM64 display path for unresolved register jumps. It propagates sets of
written registers along known graph edges and uses SSA to obtain their
values at each open exit. A call removes volatile writes and contributes
its primary result. The printer shows the target and simultaneous reaching
writes explicitly. The output does not predict where the jump lands or
claim to reconstruct the entire machine state. There is no new edge in
the caller index. Frame hiding and stack promotion are disabled on this
path. Opaque instructions, unsupported transfers and incomplete graph
edges can still force register output. The single-function display pass
now accepts up to 3,072 instructions in at most 512 blocks. Transitive
analysis retains its original limits.

After caller and guard inference, the [renderer](../crates/uda-analysis/src/render.rs)
keeps unproven entry scratch and vector registers explicit. A recovered
listing with an open transfer or unresolved input remains partial.
Vector entry values have 128 bits. The printer preserves the narrower
views used by individual instructions.

### Delaying a read

The [scheduler](../crates/uda-analysis/src/ssa/print/expressions.rs) can
fold ordinary, local, single-use reads into arguments and indirect call
targets. It can also put an operand read immediately before its ordered
consumer. It does not move the ordered operation. Within a single block
a shared SSA base and disjoint byte intervals can prove a store harmless.
This proof does not apply across a back edge. Unproven aliasing, calls
and ordered operations remain barriers.

In pseudocode, `store_pair64(dst, a, b)` evaluates both right-hand sides
before storing 64 bits at dst and 64 bits at dst + 8, in order. The
suffix indicates the width of each lane. It carries no atomicity claim.
Two known disjoint field destinations may use a parallel assignment.
The underlying SSA retains both stores. The overlap fixture exercises
17 displacements using synthetic memory.

### Structure and types

The [structurer](../crates/uda-analysis/src/structure.rs) tries converging
branch trees before lowering switches and loops. It preserves externally
targeted labels and evaluates several exit budgets on larger graphs.
The [object pass](../crates/uda-analysis/src/objects.rs) uses the call
site's register map to propagate a returned parameter, including a
non-first parameter in a sparse argument list. It can also recover a
record result when all non-null return paths agree. Ambiguous layouts,
other scalar results and incomplete exits block that deduction. Known
inherited fields carry a base-qualified name when a unique matching
base layout supports the access.

See the [comparison and caveats](quality.md) for the effects on Ledger.

## Switch arms with private branches

The [layout search](../crates/uda-analysis/src/structure.rs) keeps the
original switch plan and tries two alternatives that follow up to two
or six additional edges from an exclusive case. A candidate must reduce
the number of printed gotos, retain at least as many case labels and
improve the existing layout score.

The [switch pass](../crates/uda-analysis/src/structure/switches.rs) counts
each distinct target of the dispatch once. It can move a descendant only
when it has one incoming edge. It excludes the function entry, the
dispatch, other case entries, externally targeted labels, enclosing loop
actions, nested dispatches and blocks containing a break. Recounting the
destinations at the ends of these paths lets several arms leave through
one switch break target. Other destinations still have explicit edges.

For switches inside loops the [loop pass](../crates/uda-analysis/src/structure/loops.rs)
also tries budgets of 256 and 1,024 lines for pulling in exit paths.
Every predecessor must already belong to the region. The original
48-line budget remains available. The [formatter](../crates/uda-analysis/src/structure/finish.rs)
removes braces around case statements only for recognized statement
forms. Declarations and unfamiliar syntax keep their block.

The [graph harness](../crates/uda-analysis/src/structure/tests.rs)
includes 1,024 additional dispatch graphs with repeated case destinations,
private branches, shared continuations and loop re-entry. It compares
generated C to graph traversal with the same 40-step limit. The
[measurements](quality.md) distinguish transfer counts from nesting.

## Choosing readable layouts and expressions

The [layout search](../crates/uda-analysis/src/structure.rs) compares
complete listings. It counts jumps and single-pass blocks together,
prefers recovered loops on ties, then considers explicit transfers,
sustained indentation, long lines and size. The [join trials](../crates/uda-analysis/src/structure/joins.rs)
include ordering by predecessor count, small local prefixes, limited
nesting and a larger search for shared exits. The SSA printer also tries
a second layout when temporary elimination affects the result. Losing
switch cases carries a penalty.

The [final rewrites](../crates/uda-analysis/src/structure/readable.rs)
operate on complete constructs emitted by UDA. Consecutive early exits
can become a short-circuit guard. When statements separate two tests,
the second test stays after those statements. A simple return immediately
after a single-pass block can replace early breaks. Nested break targets
and complex return expressions block this rewrite. A pre-tested loop
can move a final constant step into a for header if it has no labels,
continues or loop-local declaration of the counter. Compound updates
require a bare identifier and an atomic second operand.

In the [SSA printer](../crates/uda-analysis/src/ssa/print/expressions.rs),
a computation used once by an incoming merge edge can move to that edge
only for a restricted set of pure arithmetic and stable operands.
Known external prototypes supply [local names](../crates/uda-analysis/src/ssa/print/locals.rs)
when their roles agree. Masks that select only bits within a register
view allow the printer to omit the intermediate truncation. Signed
interpretation and unproven upper bits still require care.

The [comparison report](../crates/uda-analysis/examples/compare_image.rs)
counts positive per-function jump differences separately. Its parameter
comparison requires three equal, known arities and recognizable simple
types at the same position. It groups pointers together and compares
integer and floating-point widths separately. It skips variadic,
hidden-result, nested and opaque cases. This measures agreement with
IDA on a subset. See [quality results](quality.md) for coverage.

## Readable control flow at shared exits

The [layout search](../crates/uda-analysis/src/structure.rs) now includes
functions with one remaining jump. It tries copying a short, pure tail
before branch reduction as well as afterwards. A single plain return
can have up to 16 predecessors. Other copyable tails keep their limit
of six. Calls, stores, memory reads, source annotations and entry labels
remain ineligible.

The [join search](../crates/uda-analysis/src/structure/joins.rs) tries
depth-first and breadth-first traversal in both successor orders. Order
matters because a join can become an internal node as soon as its last
predecessor enters the region. The conservative search requires three
incoming edges, while the other searches consider pairs and allow more
side exits. Inside a real loop, a new single-pass block cannot include
a region containing a break or continue. This preserves the original
transfer target. Loop alternatives are limited to 512 regions and must
reduce the number of jumps with at most 12.5% growth per accepted step.

Within a function, the [layout cache](../crates/uda-analysis/src/structure/layout.rs)
reuses a plan only for the same entry, pinned labels, block addresses,
line counts and complete exit expressions. Statements come from the
current candidate. The search bypasses the cache for graphs larger than
512 nodes and limits the total weight of retained plans. A new function
starts with an empty cache.

The [final formatting pass](../crates/uda-analysis/src/structure/finish.rs)
works on the printer's own block structure. It lifts an else arm after
an unconditional exit, joins complete nested conditionals into else-if
chains and puts short guarded exits on one line. It skips arms with
labels or unexpected indentation. A separate tail check removes an
explicit continue or break when reaching the end of its enclosing loop
or single-pass block already takes that edge. It follows only trailing
conditional arms, stopping at nested loops and switches.

The [graph tests](../crates/uda-analysis/src/structure/tests.rs) include
1,536 additional loop bodies with early exits, back edges and shared
paths. The interpreter and compiled printer output each use a 40-step
bound. See the [measurements](quality.md) for the limits of this check.

## Shared cleanup and early exits

The [region printer](../crates/uda-analysis/src/structure.rs) first compares
its two existing layouts. For graphs of at most 2,048 regions with at least
one jump left, it also tries [shared continuations](../crates/uda-analysis/src/structure/joins.rs).
Each candidate must reduce the goto count, stay within 20% of the original
listing size and lower the weighted cost. A goto costs four units, a
single-pass block costs three and each break or continue costs one.
These weights guide layout selection. They do not measure correctness.

* A predecessor can absorb a shared tail of at most three short lines.
  Accepted forms include simple copies, returns and empty blocks with a
  register test. The printer excludes calls, memory operations, labels,
  declarations and embedded transfers. It never removes an entry point
  or a target referenced by an already printed jump.
* For more complex branches, grow a region from a single entry. Each
  additional block must have all its incoming edges inside the region.
  A candidate stops at 64 blocks or 480 lines. A continuation needs at
  least three incoming edges from the region. Keep unrelated exits
  explicit and pin their labels, then try ordinary branch reduction.
* When several paths still need an early exit to the same continuation,
  a single-pass block lets them use a local break. Cleanup runs once
  after the block. Existing loop and switch exits remain inside their
  own constructs. An open switch, an edge back to the entry or a second
  entry into the interior prevents that grouping.

A self-loop whose test uses a body-local declaration now tests the value
inside the block. This keeps the declaration visible without evaluating
the producer twice. A value declared outside the loop can still use a
trailing condition.

The [graph tests](../crates/uda-analysis/src/structure/tests.rs) compare
compiled output for generated integer graphs with an independent walk.
They cover cycles, repeated switch targets, shared returns and branches
that converge on a common suffix. See the [measurements](quality.md).

## Loop tests and single-use values

The [latch printer](../crates/uda-analysis/src/ssa/print/latches.rs)
recognizes a self loop whose conditional back edge carries one or more
constant counter updates. A latch is the block that branches back to
the loop header. For example, the following two fragments are equivalent
when the old offset is dead on exit and the update uses unsigned arithmetic.

```c
while (true) {
    merged = (arg1[(byte_offset - 8) >> 3] + merged) ^ 5;
    if (byte_offset == 8) break;
    byte_offset = byte_offset - 8;
}
```

```c
do {
    merged = (arg1[(byte_offset - 8) >> 3] + merged) ^ 5;
    byte_offset = byte_offset - 8;
} while (byte_offset != 0);
```

The zero-trip guard still runs before entry. Adding the step to both
sides preserves equality modulo the register width. The printer requires
the declared width, comparison and update to agree, including for 32-bit
values in 64-bit register slots. It leaves ordered comparisons alone.
Every changed destination in a parallel copy must be an independent
induction variable with a unique name and no use outside the block.
Updates stay simultaneous. Pointer recurrences retain full-width rules.

For [multi-block loops](../crates/uda-analysis/src/structure/loops.rs),
a trailing test can move to the closing brace when exactly one edge
returns to the header and the test remains the final top-level transfer.
An earlier continue could skip the original test. A variable declared in
the body could go out of scope. Either case keeps the explicit branch.

[Read scheduling](../crates/uda-analysis/src/ssa/print/expressions.rs)
accounts for unconditional returns created from shared return blocks,
indexed reads through a loaded pointer and ordinary store addresses.
It retains the memory dependency checks and excludes ordered operations.
The [local printer](../crates/uda-analysis/src/ssa/print/locals.rs)
can substitute short chains of single-use arithmetic rooted in immutable
inputs across blocks. It keeps mutable joins and loads out of those chains.
These transformations apply to the listing. The SSA graph remains
available for inspection. See the [measurements](quality.md).

## Indexed records and induction variables

The [array analysis](../crates/uda-analysis/src/objects/arrays.rs)
collects offsets, widths and read/write direction under each candidate
base. A masked subscript can establish a row even if its observed fields
are the same width. When a compiler folds the scale into a mask, the
analysis divides the observed byte displacement by its power-of-two
alignment. For example, a masked displacement of `x & 96` can be
represented as index `(x & 96) >> 5` with a stride of 32. That stride
is a compatible view. A subarray of a different source type can produce
the same arithmetic.

For uniformly sized accesses the view needs at least two aligned fields
and evidence from a bounded index or a stepping cursor, or at least
three aligned fields at an explicit stride. Incompatible strides, an
overlap, a field crossing the row boundary or fixed accesses suggesting
a header prevent this inference.

[Induction analysis](../crates/uda-analysis/src/ssa/induction.rs)
looks for a full-width two-input phi with one constant self update.

* A pointer entering the loop can be a row cursor. The magnitude of the
  step gives a possible stride and its sign determines the direction.
  If the seed points inside a record, rebasing requires every cursor use
  to be a recognized field address or the update. Both incoming values
  must have a single consumer. Escapes keep the original addresses.
* A byte offset entering the loop needs a seed aligned to the access
  width, an independent base and a matching step. A reverse read at
  `base - 8 + offset` becomes `base[(offset - 8) >> 3]` for 64-bit
  elements. The offset remains a byte count in comparisons and updates.
* A pure single-use update can be printed as part of the parallel copy
  on the back edge. The branch still tests the old value. The underlying
  SSA retains the original address expressions and memory operations.

These checks do not establish array bounds, original source field names
or a unique object layout. See the [comparison and limits](quality.md).

## Parameter views and inherited fields

On ARM64, `Ssa::views` keeps evidence for printing a parameter separately
from the machine type. The object index tracks accesses by function,
argument position and a path of up to six byte offsets. Forwarding can
rename an argument. Identical record shapes alone never join two paths.

* A read-only 64-bit slot at zero with no siblings can extend a pointer
  chain if its child has compatible accesses. A wrapper can thus show
  `ptr<ptr<bits32>>` even if it only forwards the argument. The number
  of levels is inferred from observed dereferences. A struct with one
  observed pointer member can have the same layout.
* At least three aligned, uniform offsets permit array syntax. The
  printer divides byte offsets by the element width for reads and writes.
  This conveys access patterns without claiming an array length.
* Two widths at the same start are retained even when the record
  conflicts. A comment identifies a possible union or partial access.
  The underlying operations retain their widths. Overlap at different
  starts alone does not justify a union comment.
* For a resolved Itanium class, an inherited-field note requires one
  matching base subobject with a compatible field at the adjusted offset
  and the same observed width. Table pointers and ambiguous matches are
  skipped. The note describes a layout match, not source-level ownership.
* A small masked displacement or a choice between small constants in an
  address can provide pointer evidence for a full-width input or call
  result. Arbitrary register addition alone is insufficient.

See the [measurements and reproduction instructions](quality.md) and
[object tests](../crates/uda-analysis/tests/flow/objects.rs).

## Region selection and memory-aware printing

The renderer tries a second layout when the first retains at least two
jumps. It compares complete listings, including transfers inside loops
and switches. It charges for single-pass `do … while (false)` scopes and
limits growth to 20%. The original layout wins ties.

- Empty forwarding paths can be bypassed. One predecessor may absorb a
  shared, short, side-effect-free register test as a short circuit.
- The loop pass can include small exit paths with no independent entry.
  It compares a header exit with a frequently used continuation. Two
  switch cases may share a body through fallthrough only when the switch
  and the preceding case account for all incoming edges.
- On residual graphs of up to 512 regions, forward and reverse dominance
  identify candidate joins. A local break scope needs three or more
  incoming paths, an acyclic body, no external entry and complete
  reduction. Embedded targets remain pinned. Failed proofs leave the
  explicit transfers in place.

The expression scheduler follows a single-use definition to its latest
eager consumer within the block. It can delay ordinary reads across
ordinary reads. A store must be disjoint by byte range on the same
stable base. Unrelated pointer names alone prove nothing. Calls, ordered
operations, unknown writes and lazy data arms block the extension.
Unconditional edge copies are eligible when there are no edge-specific
calls. This assumes ordinary memory and does not model fault ordering
between independent reads.

A single-use scalar call can move into an immediate store or a final
branch predicate. Its instruction address stays beside the call.
Compound field assignments require the original SSA addresses and
access widths to agree. The graph and memory definitions remain
available separately from this display.

## Conditional definitions and unresolved transfers

When an incoming value is missing, UDA follows the payload and known
discriminants through simultaneous phi copies. It checks each distinct
incoming state, including loop back edges. A reachable read, a missing
edge or an exhausted analysis budget leaves the value unresolved. A
store counts as a read of its source even if a human might recognize an
unused field in the output structure.

A straight-line ARM64 stub ending in an unresolved `br` can now have a
partial SSA listing. For example, a listing can end with

```text
indirect_jump(x2 = loaded3) with (x0 = loaded, x8 = loaded, x9 = loaded2);
```

The target and other register writes describe one simultaneous machine
state. The destination, return type and complete argument list are
unknown. This path accepts only scalar register assignments with a
computed target and a separate write to x0. Stores, stack changes and
branches with unproven side effects stay on the conservative path.
Consumers of the Rust API and JSON should handle `Exit::Indirect` and
its `pc`, `register`, `target` and `writes` fields. The display path is
excluded from caller signature inference.

The structurer revisits diamonds after loop, switch and branch-tree
lowering. Labels referenced by embedded jumps remain independent entry
points. The printer can reuse a declaration across disjoint join
lifetimes of the same type. It excludes deferred stack arguments and
their operand chains. A single-use expression can cross blocks when its
operands are immutable inputs and it has no memory reads.

## C++ inheritance and object layout

Run `target/release/uda IMAGE classes` to list recovered classes and
`target/release/uda IMAGE classes --json` to inspect the graph by
descriptor address. In Rust, use `Session::classes()`. Decompiled receiver
records include direct bases. Where a receiver can be associated with a
class, its listing also shows base access and offsets.

The reader handles 64-bit little-endian Mach-O images using the
[Itanium C++ ABI](https://itanium-cxx-abi.github.io/cxx-abi/abi.html#rtti).
It reads classic dyld bindings and supported chained fixups, and
distinguishes local rebases from bindings to the three ABI class
descriptors. The hierarchy uses descriptor identity, so identical
display names do not merge classes. Virtual bases require an additional
lookup through the most-derived object's table group. The signed
`virtual_slot` is a byte displacement from a table address point.
`subobjects` gives resolved offsets within the object, or null if evidence
is incomplete. A shared virtual base appears once. Repeated non-virtual
bases can appear at different offsets.

For example, the [inheritance fixture](../crates/uda-analysis/tests/fixtures/inheritance.cpp)
places Left at +0 and Right at +8 in Both. They share Root at +16.
Repeat instead contains two Root subobjects at +0 and +16. Table
entries can include adjustor thunks. A slot identifies the address
actually stored there. It does not establish the original C++ declaration.

Recovery depends on available local metadata. External base descriptors,
missing RTTI, unsupported fixups, ambiguous construction tables, and
over-budget graphs can leave classes or layouts absent. The access flag
distinguishes public from non-public inheritance. Private and protected
inheritance share the same representation. Method lists stop at the
first unresolved slot. UDA does not infer a class hierarchy from a shared
function address alone.

## Recovering arguments at callback boundaries

Call-site evidence is kept separate from the published prototype.
A wrapper can receive a concrete table from its callers while a separate
owner of the destination establishes the argument prefix. UDA checks
the current invocation's table and the independent owner's register
setup before dropping a possible suffix. The stack analysis needs the
callee graph to distinguish private record initialization from outgoing
stack arguments.

A separate check handles unguarded compact dispatch in small record
copy routines. It requires returning copy arms through the next function
boundary, a table witness for every arm, and no input beyond the source
and destination. UDA leaves the indirect branch unresolved when the
discriminant range is unknown.

## Masked switches and virtual return types

For a selector masked by 3, 7, 15 or 31, the printer evaluates the
original SSA predicates for every possible value. Interior tests need
a single incoming edge and an empty body. A store, a parallel copy or a
shared entry ends the traversal. All leaf destinations must survive.
If the switch introduces more jumps after loop and branch layout, UDA
keeps the original branch layout.

On ARM64 the repeated virtual dispatch analysis retains the table
addresses observed for argument zero. It matches two full-width loads
against the receiver passed to each call and checks the slot against
every observed table. One table can supply a class layout. Several
tables can agree on the return type while leaving the class open.
An anonymous name such as `object_100059a98` identifies an observed
vtable address point. It cannot establish a source-level class name or
an inheritance relationship.

The analysis uses the existing bounded candidate index and applies to
two matching virtual calls with corroborated receiver and argument
setup. At most eight observed targets are inspected. Each must be a
leaf within 256 instructions with a scalar SSA result and no graph
warnings. Disagreement leaves the callback prototype open. The
`virtual_result` field records consensus separately from a caller's
`result_view`. UDA preserves the indirect operand, candidate list and
unresolved target warning. An unseen implementation could differ.

## Cross-block lifetime and type analysis

The printer computes live ranges backwards through predecessor blocks.
Phi operands are read on incoming edges, and operands of a folded
expression stay live until the expression is printed. Compatible loads,
comparisons, arithmetic and merge values can share a name only when
their live ranges are disjoint. Prefer a direct connection to a join
over reuse based on register or operation. Keep callback declarations
and reconstructed records separate. The SSA values remain independent.

For residual control flow, try reverse postorder with both branch
preferences alongside the earlier trace layouts. Repeated branch-tree
folds retain labels required by previously embedded jumps. A bounded
search moves short runs next to their predecessors and recomputes guard
ranges, labels and transfer costs. The search never moves the entry
block or duplicates a body.

The ARM64 caller index tracks the original argument behind each
full-width register copy. A join keeps an origin only when all incoming
paths agree. Direct loads and stores provide access widths. Propagate
them back through direct call arguments to a fixed point, including
recursive edges and register permutations. Multiple access widths yield
a generic pointer. A conflicting narrow copy blocks the hint. Apply hints
to unknown or 64-bit untyped words and check sparse register positions
before refining a callee prototype. No new argument or target is created.

The index uses a bounded scan for up to 4,096 functions and incremental
observations from desktop analysis for larger images. Incomplete graphs,
unknown calls, budget limits and unobserved functions can leave types
unresolved. This pass addresses pointer parameters. Source-level class
hierarchies and complete return-type inference remain open.

## Volatile stack depths and forwarded slices

AArch64 monotone stacks can use one register for the key base and a
different scratch register for the payload base. Track exact copies of
the logical depth through register moves and exclusive spill slots.
Every depth change invalidates the old copies. A pop must follow a
failed strict comparison and read the parallel payload at the same
decremented index. A push at depth two or above requires the preceding
byte key to be strictly smaller than the new key, which is at most 64.
With one sentinel, the largest push index is 65. Keep the frame if any
path loses the bound, the two arrays overlap, or the search runs out of
budget. The normal region check still verifies the byte extent of each
access and checks the epilogue.

When analyzing a forwarding wrapper directly, inspect each indexed caller
for a bounded byte slice. Require the wrapper to preserve the pointer and
length, and three independent callers to support the receiver adapter's
three-register boundary. This inference belongs to the tail call. It
does not install a prototype for the indirect destination.

## Local receivers and single-use expressions

A wrapper may install a callback or construct a receiver before it forwards
an argument. When an ARM64 call lacks a concrete incoming context, the
analyzer can start with an empty context and follow a single forwarding
target. This search has a separate 2,048-instruction budget. It uses the
existing path-specific dispatch analysis, requires actual dispatch resolution
and intersects child reads with the registers live at each call. Different
observations at two call sites remain separate. An unresolved child,
unsupported read or exhausted budget leaves the original uncertainty in place.

The printer reverses typed integer comparisons for negated Boolean results.
It can fold a single-use load into an eager two-way test and reuse an
unconditional predecessor for a returned phi input. Independent reads stay
ordered. A direct scalar call can move into a return through at most five
single-use, eager assignments with no intervening effects. The instruction
address stays on the line containing the call. Multiple outputs, tentative
arguments, conditional operands and unresolved targets retain explicit steps.

## Register lifetimes and branch trees

AArch64 callers sometimes move both results before testing a Boolean
status. Track the status and payload separately through the moves. The
producer must define the second word on every success path. A 32-bit
register write zero-extends into the 64-bit register. If the caller copies
the payload into a scratch register, check its lifetime on the empty
path, including the first use in a tail callee. For a saved copy, require
an overwrite before any use on every empty path.

For a merge with an unknown operand, evaluate branch tests under that
predecessor's constants. A pure test chain can jump directly to a proven
terminal suffix if no skipped definition is used. Where the graph also
contains effects, retain its instructions. An inactive phi operand can
omit a copy only if it has a single use and all reachable paths from the
incoming edge avoid reading it. The interpreter leaves that operand
undefined so an accidental read fails.

The residual layout pass compares branch trees at two depth limits.
It moves only exclusive descendants, keeps the common continuation once,
and preserves other destinations as labeled exits. It uses the tree only
when the combined cost of the layout and its internal jumps decreases.

An ARM64 virtual tail call requires repeated dispatch through the same
receiver slot, an indirect branch through a volatile register and a
verified frame restore including the link register. A receiver copied
back from a saved register must match the base of the table load.
For a two-site method, both observed target sets must agree before UDA
infers a receiver and one integer argument. A page-local candidate list
is insufficient. The wider index is bounded and cached. The destination
remains dynamic and inferred sites remain marked in the graph.

## Forward guards and closure recovery

The residual graph planner compares two branch traversal orders, two
fallthrough path orders and address order with the entry first. It ranks
them by emitted transfers after arm movement and guard recovery. A forward
branch may enclose up to sixteen blocks and four levels of guards. A pinned
label, an external incoming edge or a crossing interval prevents folding.
Moved arms contribute edges from their new source. Switch targets retain
their multiplicity.

For ARM64 entry closures, track an address-taken local containing a known
function and the table passed with it. Three rebased invocation slots must
load the same receiver word and forward it to a common indirect shim.
Check live register dependencies and stack use before inferring an empty
argument list. The observed destination stays a candidate. Other callers
can still supply different values.

When the prologue saves registers before allocating locals, the printer
can map both adjustments and the incoming stack pointer onto one byte
array. The check requires matching restoration and fixed SSA offsets.
The view preserves save and restore accesses. Only the separate memory
analysis can prove that indexed writes are disjoint from them.

## Nested loop exits, shared switches and recursive slots

The final loop pass recomputes predecessors after each layer, up to twelve
layers. An inner loop exposes one continuation. Additional escapes pin
their targets, which prevents the outer pass from absorbing an external
entry. A switch can share one continuation through a break. If that path
leaves the loop, a second break at loop scope handles the outer transfer.
Case bodies with unrelated incoming edges stay outside the switch. Small
branch arms with a single incoming transfer can move beside their test
when both transfers were explicit.

ARM64 self-recursion can reuse the fixed-slot walk when every access stays
within the current frame. A separate proof covers a full-width entry spill
at offset zero reloaded immediately before recursion. It checks overlapping
ranges, stack-derived aliases and direct callees. A trial SSA build must
show that deleting the spill and reload leaves no use of the input. A
decoded terminal BRK is allowed. Unknown transfers remain barriers.

For complete direct tail wrappers, the renderer compares SSA input sets
before and after narrowing the recursive signature. Only inputs lost as
a consequence of the change are removed. The search is bounded to six
rounds and 4,096 decoded instructions. Unresolved, indirect and nonstandard
result paths keep their conservative signatures.

## Residual control flow and argument positions

After reducing diamonds and simple loops, the final loop pass isolates
disjoint single-entry bodies. It retains one normal exit and labels other
escapes. Their destinations stay outside subsequent folds. A live switch
blocks this conversion because it can capture a loop break. Residual
switch keys with the same destination share a transfer. The renderer
uses an alternate path layout only if it creates more fallthroughs.

A sparse mask records only the actual integer register reads. The printer
marks gaps as unobserved in signatures and uses a register-labelled
placeholder at calls. No read or argument type is invented for a gap.
A recursive trailing parameter can be removed when its only SSA use
forwards it unchanged into its own argument slot. Nonstandard ARM64
helpers may expose register writes and caller-frame effects explicitly.
See the [signature audit](quality/signatures-34.csv) for the limits.

## Expression scheduling and type evidence

A single-use read may move into a complete direct call when its argument
is unconditional and no intervening effect can invalidate the read. Only
one argument can carry a moved read. A scalar call ending an unconditional
predecessor can assign directly to the sole compatible join variable.
Short terminal arms can become guard clauses.

Layout discovery follows six compatible levels while call contexts retain
the smaller search bound. Equal-width scaled indices can recover array
accesses. Nullable record selections preserve an agreed layout. A predicate
can share a return type with zero or one, and a pointer can share a return
type with null. Nonzero sentinels cannot establish a nullable pointer.

`Ssa::enum_candidates()` reports integer inputs used exclusively in
same-width equality tests against at least three distinct constants. It
retains the underlying type, numeric labels and default behavior. The
comparison report exposes those values for review.

## ARM64 register lifetimes and local storage

* A hidden output buffer can coexist with an unchanged X0. For a fully
  decoded leaf, check every instruction for writes to either width of X0.
  Reuse the incoming operand only when the site identifies it unambiguously.
* For optional arguments merged from unavailable words, follow the callee's
  SSA branches under the caller's known zero arguments. A reachable use
  blocks the inference. The check explores at most two callees per body
  and disables recursive specialization.
* A straight-line packed load can consume and replace a saved register.
  Require disjoint loads covering all eight bytes and closed arithmetic
  over the loaded values. Report the machine inputs and outputs separately.
* Plain stores preserve register copies for index bounds. Pointer records
  can share storage with a bounded result when the final copy uses only
  fixed local reads and no loaded word becomes an address. Calls, backward
  edges and unrecognized effects block this copy proof. All original
  memory operations remain visible.

## Register dependencies across Darwin ARM64 calls

UDA replays local callback evidence inside a callee before propagating
uncertainty to its callers. A register flows across an edge only if its
incoming value survives to that instruction. Every remaining path counts,
including loop back edges. Unsupported instructions keep their uncertainty.
An inferred register bound does not assign a global prototype, change a
destination or authorize removing a memory operation.

* A method can be called directly through a register on one path and
  through two compiler-generated helpers on another. Matching the saved
  receiver, slot, scratch registers and local storage lets UDA show the
  helper's machine inputs separately from regular parameters.
* UDA traces a receiver and its method table back through register copies,
  stack spills and short wrappers. At least two distinct observed methods
  must support the inferred input bound. When the caller uses X1 as a
  second result, each method must define it. A conflicting spill write,
  an extra argument setup or a missing method can block the inference.
  The listing labels the evidence because unseen callers may supply
  other tables.
* Stack records can be initialized inside a branch with its own frame.
  UDA checks the matching restore and the extent of the writes. A vector
  saved on the stack and duplicated inside a record also needs a read
  from the original spill after the call.
* Some status functions define X1 only when X0 is zero. UDA tracks the
  two status values through joins, clears evidence across calls, and
  checks the consumer's branch before displaying a second result. A
  wrapper can also forward a nested pair on one path and return zero on
  another. The result applies to the guarded invocation only.

## Darwin ARM64 call and frame recovery

A call can have a known argument list even when the runtime destination
is dynamic. UDA keeps the indirect operand and records the inference in
`site_evidence`. These local decisions do not assign a global signature
to a method slot.

* For repeated method calls UDA tracks saved data and table registers
  through private spills. At loop headers and joins it keeps only facts
  shared by all incoming paths. A pointer and a subtracted length must
  refer to the same index definition. This establishes the argument
  relationship without assuming the index is in bounds.
* Repeated reads from caller-provided result storage can establish X8
  as a machine input. The renderer keeps it separate from ordinary
  arguments. Darwin thread-local descriptor calls use the thunk prototype.
* A partial overwrite invalidates a spilled pointer. A fresh full-width
  store can establish a new value. The intervening stores remain visible.
* A receiver adapter may pass X1 and X2 through unchanged. UDA checks
  observed direct callers for a complete register setup and an immutable
  byte range. Conflicting callers disable this inference. At a join, the
  pointer and length must be valid on each incoming edge separately.
* Matching calls can pass either a saved context or an address inside
  the caller's frame. UDA checks the definitions of the saved receiver
  and table, the method offset, the candidate sets and the unused higher
  argument registers. Spilled receiver pairs require separate evidence
  from a literal and a subrange through the same method.
* An unknown call invalidates the value of a spilled pointer. An intact
  word reloaded solely as an argument to the next callback can remain
  an explicit load from a local buffer. UDA does not substitute the
  earlier pointer or use the reloaded value to prove memory bounds.
* A loop that pops a callback and argument from a two-word record needs
  a matching count guard, decrement, stride and loop edge. For Darwin
  `open`, the optional mode needs a full outgoing word with a fresh
  flags setup and the same frame checks as other outgoing arguments.

## ARM64 result lifetimes and local buffers

For small images the caller index tracks what happens to a result after
each observed direct call. If a merged scalar return contains an
unspecified value, UDA can infer a void return when all observed callers
overwrite X0 before use. A return-only leaf can also omit a passthrough
operand at a call where the incoming X0 is unspecified and the call
result is dead. The call itself stays visible.

A pair return can print `return (0, _);` when the second word is absent.
This requires a constant zero tag on the same incoming edge as the
unspecified payload and an immediate zero test at every observed call.
If the caller can pass X1 on to its own caller, the next level must
overwrite X1 before use. An intervening direct call needs a body that
neither reads nor forwards the incoming word. This analysis is bounded
to observed calls. It cannot establish a public ABI for unseen callers.

A short tail adapter may expose saved registers as inferred inputs from
one observed caller when every incoming path defines the registers.
The adapter may copy them or form aligned addresses and retain barriers.
A load through such a register requires stronger evidence. A copy helper
that saves the destination and tail-calls a known memcpy or memmove
can return both the normal result and the saved register. The full
source range must fit the common caller allocation.

For a leaf with a contiguous save area and no frame pointer setup,
conditional spills can stay as loads and stores in one local byte buffer.
All exits need matching restores. UDA keeps the original memory operations
if initialization differs by path. For tagged stack pointers published by
compare-and-exchange, a volatile scratch register can expire at a direct
call. Discarding a potential argument requires evidence from the callee
read analysis. The atomic operation remains explicit.

## Callback paths, return registers and stack reuse

ARM64 callback contexts retain concrete addresses along up to three
intermediate record pointers and one final field. Each hop must have a
live definition with the same value on every incoming path. A changed
receiver gets its own analysis. Re-entering the same function with the
same context cannot add another live argument through that cycle, since
each forwarding edge only removes registers. Separate invocations keep
their own evidence. An open wrapper can still have additional known
arguments at one call site.

The printer can declare a value used exclusively as an indirect callee
as a function pointer. Incomplete or conflicting evidence keeps an
ellipsis. This does not determine the numerical target.

When a caller consumes two result registers, UDA now walks backwards
from returning exits through shared epilogues. A wrapper forwards the
result only when every returning path reaches the same direct callee
with neither register modified or consumed after that call.

For a reused stack offset, UDA checks the width of the most recent
definition across all predecessors, including loop back edges. A narrow
overwrite cannot provide the high bytes of a later wide read. A separate
frame check recognizes saved vector pairs and a page touch between two
stack adjustments while leaving both memory operations in place.

## Calls and memory versions

For an ARM64 direct call, UDA can describe up to 16 writes as a formal
argument, a constant byte offset and a width. A wrapper can pass an
adjusted pointer to another summarized function. UDA composes those
offsets with checked arithmetic and uses the observed ABI register mask
to match sparse arguments. The call itself stays in the listing.

Memory SSA preserves a field across such a call only if all writes are
disjoint on the same base. Two different pointer arguments can alias.
A single unconditional 64-bit store of a formal argument in a one-block
function can also supply the value of an exact reload. Conditional or
partial writes invalidate overlapping bytes. Unknown calls, missing
signatures, unsupported effects and ordered operations remain barriers.

Argument recovery checks shared predecessors separately for each set of
live registers. An active cycle blocks inference. The evidence threshold
excludes every participating function. For a tagged local passed into a
dispatch adapter, a negative frame-pointer displacement is converted to
a stack offset only when one live allocation dominates the setup and
the frame pointer is stable. The independent caller checks still apply.

## Nested records and expressions

ARM64 tracks up to three pointer loads from an input record. The key
includes the function, argument position and ordered byte offsets. A
direct call with a child pointer prefixes the callee's paths with the
path to that pointer. Recursive paths stop at the same depth limit.
UDA combines local reads with layouts from direct callees and propagates
the requirements back through wrappers. Two parameters with identical
outer shapes can still point to unrelated children. Conflicting fields,
insufficient layout evidence and virtual table slots stay untyped by this
pass. If propagation exhausts its budget, UDA discards the child layouts.
These hints do not select call targets.

The printer can show `arg1->field_18->field_8` when the first load has
a single unconditional use as the base of the second load in the same
block. Reuse or an intervening store keeps the temporary. Offset folding
uses the arithmetic width of the original instructions and leaves frame
arithmetic and changes of width intact.

## Indexed records and C++ methods

The ARM64 pass recognizes a 64-bit base plus a scaled 64-bit index.
A constant shift or multiplication supplies the stride in bytes. UDA
checks accesses through the computed pointers for mixed field widths
and rejects overlaps, inconsistent strides and fields that extend beyond
an element. An input with a separate fixed header keeps its original
view. The inferred record exposes its byte stride in JSON. The listing
uses a hexadecimal suffix such as `_s10` for a 16-byte element.

The compiled `Inventory::lookup` fixture combines a nonvirtual method,
two nested record pointers and an indexed row. UDA recovers the receiver
from a const-qualified Itanium symbol, accesses through the first argument
and a unique matching named primary virtual table. Ordinary static methods
and namespace functions do not get this inference. A stripped image needs
other evidence. This pass does not identify secondary base classes.

## ARM64 calls at control flow joins

After decoding branch targets, check direct calls followed by a shared
continuation beyond the final 256 bytes covered by the existing exit
analysis. The extra pass has a budget of 2,048 instructions. It requires
a nonreturning destination chain and an independent route from the entry
to the continuation with all proposed fallthrough edges removed.

For a method adapter that reads a 32-bit scalar by address, UDA can
infer two arguments when the caller passes a matching local word and
the adapter loads its method into `x2`. The incoming `x3` must have both
entry and clobbered sources, with no fresh write in the call block.
Two independent callers must show a local address and clobbers of
`x3` through `x7`. This is a site-specific inference. The adapter's
signature and the method destination can remain unresolved.

## ARM64 callback arguments and stack records

A callback can take the data word from a receiver pair and a pointer to
a local context. Recognize a contiguous two-field initialization before
the method load. Keep both stores and the indirect destination. A paired
receiver and constant byte slice can also have displaced stores when
higher registers are clobbered, the byte count matches and all paths
leave the low outgoing word untouched.

For tagged records, follow predecessor blocks to the allocation and
check that the record fits below the saves. Require independent layouts
before treating the stores as local. A delayed address calculation can
reuse the register that previously held the tag.

An exact reload before an overlapping write supplies evidence for a
private spill. Keep the memory accesses. For a three-register receiver
adapter with spills, require four independent callers with matching
clobber bounds and reject conflicting bounds.

A saved result pointer may survive unrelated atomic operations. A tail
exit needs a matching restore and a successor that cannot use the
incoming result register. The bound describes the extent of accesses.
Individual fields can still be uninitialized.

## ARM64 register lifetimes

A checked span helper can return a pointer in `x0` and a length in
`x1`. Track the full-width subtraction and guarded pointer selection.
Preserve incoming `x1` on early exits that leave it untouched. Require
caller evidence for the second result. A later clobber ends that value.

For a missing argument used once, follow register copies and a known
zero through at most five terminal adapters and 96 instructions. Emit
`unused(xN)` only for the proven invocation. Keep the argument position
and the original call evidence. Unknown branches or reads block recovery.

Track tagged local pointers through copies, small offsets and atomic
compare-exchange. Retain the atomic operation and reject dereferences
through the encoded value. Stop on unsupported uses or exhaustion of
the 256-instruction budget.

## Forwarded arguments and stack ownership

UDA checks whether an ARM64 callee keeps stack accesses inside its own
allocation. The check follows direct tail transfers after stack release.
It retains the caller's memory operations because pointers in registers
can still refer to those locals. For two local records, a readback of
the first record can support an argument count when the extra registers
are clobbered and at least three independent callers agree. Each reaching
definition of a saved register used for a store must name a bounded local.

A caller-supplied method table can narrow the remaining forwarded register
mask for one call. UDA checks the newly resolved callback and its live
dependencies with a depth and instruction limit. A separate inference
matches two calls with the same receiver and table definition, slot and
scalar setup when a previous call clobbered every extra register at one
site. The dynamic destination remains visible.

For a byte slice passed through a receiver adapter, UDA checks the length
against the bytes written on each path. It requires independent evidence
for the three-register method signature. These inferences apply per call
and do not establish a complete entry signature.

## Interprocedural buffer lengths

On ARM64, a direct callee can supply a set of byte values written to a
known offset in its hidden result buffer. Recovery requires evidence on
every normal return. The caller filters those values using the guard
on the path to the indexed access. A tag that skips the loop contributes
no bytes to that access. Fixed reads count at their full width when
checking the buffer extent. They do not establish initialization.

For short formatter helpers, bounded evaluation checks that each returned
offset is below the caller's constant capacity. Reverse fills keep the
start pointer and length paired on each path through a join. An unknown
bound, exhausted proof budget or mismatched slice leaves the corresponding
access explicit.

## Stack storage across calls

A matched pair of vector saves and immediate reloads at the same positive
stack offsets can supply evidence that a caller is preserving local data.
The analysis checks frame bounds and intervening writes and retains both
memory operations. In nested dispatch, a possible argument can participate
in call replay when every reaching definition is a local write. A call
with no observed register inputs needs a bound on every forwarded bit
before UDA prints an empty argument list.

For a small tail adapter, a single caller can supply an inferred
`caller_sp` when the adapter only forms aligned addresses within the
verified allocation and copies argument registers. Recovering loads or
preserved registers still requires multiple sites. Tail-only functions
with their own allocation must release it at every returning exit.

For a countdown tested by a 64-bit sum against zero, UDA checks the
step, initial counter, and limit on each incoming path. It keeps separate
pointer ranges for up to eight proven iterations and retains early exits.
A side entry, unknown count or nondivisible stride prevents this proof.
See the [coverage audit](quality.md#forwarded-arguments-and-explicit-frames).

## Shared dependencies and loop guards

The [version 7 benchmark](quality.md#version-7-benchmark) exercises
shared direct calls, masked loop entries and dynamic callbacks. The
ARM64 analysis visits small direct dependencies in callee-first order
for eligible wrappers with multiple calls and frame accesses. A wide
argument prefix requires four independent setups, a clobber bound and
no observed extra register writes. The inference stays attached to the
individual call. A store on another path can be excluded when every
incoming path back to a previous call is free of stores.

The stack interval analysis carries unsigned bounds through saved copies,
bitwise OR and leading-zero counts. A 64-bit subtraction can supply a
negative displacement within one block. The resulting access still has
to fit entirely within local storage. The SSA simplifier can discard an
unknown phi input when prior tests of the same immutable input exclude
the edge for every possible low byte. It stops at joins and keeps the
edge if even one input can reach it.

## Design and research

The target workflow is to select a function, inspect its pseudocode and follow a
call to another function without losing the original call site. This is based on
the [Hex-Rays interaction guide](https://docs.hex-rays.com/8.4/user-guide/decompiler/interactive).
The [desktop](reference.md#desktop) and CLI share the Rust analysis library.
The desktop worker indexes basic block ranges for function lookup and
queues F5 requests between functions. Static address propagation identifies
candidate data references. The desktop groups references inside a string
under its declaration and keeps each exact destination for navigation.
Analysis is static and offline.

### Stack variables and register lifetimes

At a conditional move the analysis combines the possible local offsets
from both inputs. At a control-flow join a missing pointer definition
invalidates the spill for reloading. A call that might write the slot
does the same. The bytes remain in memory, and a full store can start
a new lifetime. Ordered accesses retain their width and ordering.

The ARM64 hidden result analysis follows X8 and a saved copy separately
on each path. Calls can leave a stale alias, so the program must restore
the saved pointer before dereferencing X8 again. Indexed stores use the
largest possible offset plus the access width. Both buffer-only returns
and combined scalar and buffer returns require bounds. If a direct call
immediately follows a frame setup in X8 and the callee may read it, an
unconfirmed argument remains visible.

A separate proof tracks literal status values through register copies.
When the callee supplies X1 on every success path and the caller skips
X1 on failure, that invocation can display a second result. Other callers
retain their own conventions. See the [audit](quality.md#stack-variables-and-register-lifetimes).

### Callback and output recovery

The ARM64 analysis tracks a returned table through register copies and
loop edges. A conflicting or missing incoming definition prevents a
candidate match. A bounded traversal follows direct callees of candidate
methods and checks for agreement on the inputs. The call remains indirect.
A separate inference matches a receiver and table from adjacent words
of one object with a constant byte string and its exact length. A wrapper
can use this bound without assigning a global prototype to the callback.

For hidden output buffers, reverse control flow identifies stores that
can reach the call. Later stores to the same bytes remain visible and
can prevent recovery when a loop reaches the call again. On x86-64,
shared callees are processed before their callers when building stack
summaries. See the [measurements](quality.md#dispatch-and-output-buffers)
and [compiled comparison](quality.md#version-6-benchmark).

1. Seed a function index from text definitions, the normalized image entry
   and direct call destinations. Keep origin and address separate from names.
2. Decode reachable instructions with the existing Rust decoders. Use
   [iced-x86 flow metadata](https://docs.rs/iced-x86/latest/iced_x86/enum.FlowControl.html)
   and typed AArch64 operands. Split blocks at branch destinations, separate
   calls from local successors and record unresolved transfers.
3. Lift machine operations to a width-aware expression representation. Recover
   candidate integer inputs using register reads before writes along reachable
   paths. Propagate callee input requirements back to call sites.
   See [AAPCS64](https://github.com/ARM-software/abi-aa/blob/main/aapcs64/aapcs64.rst)
   and [Windows x64](https://learn.microsoft.com/en-us/cpp/build/x64-calling-convention).
4. Structure unambiguous loops and conditionals. Keep labels for other graphs,
   raw instructions for unsupported operations, and a machine address for each
   block and call. Never invent a destination for an indirect call.
5. Check optimized programs against known source, including repeated calls,
   branches, back edges, and indirect calls. Treat plausible-looking output
   as a hypothesis until the control and data flow have been checked.

## Interpreting a trace

See the [example commands](reference.md#decompile-and-follow-calls). The
`functions` command lists the initial candidates. Direct calls can introduce
additional functions during traversal. Thin 64-bit Mach-O files can retain
linker function starts even when local symbol names are gone. The search
uses the preferred virtual addresses from the file.

* `trace total --to adjust --arguments` includes one entry for each call
  instruction on a shortest path, including parallel edges. Pseudocode and
  argument reports describe the complete recovered bodies of the selected
  functions, so they can include calls outside the path.
* For each inferred integer argument, a backward search finds the last
  write on each incoming path. At a loop header it considers the entry
  path and the back edge. A write is a machine instruction address. Inspect
  it in `decompile total --blocks`. A write may itself read other values.
* `trace adjust --callers` reverses the search direction. Printed arrows
  still point from caller to callee. Warnings about the caller index apply
  to the full search, including candidates outside the displayed chain.
* `trace apply` shows an unresolved callback. A register or linked pointer
  slot can yield an inferred target when all recovered incoming paths agree
  on a known function start. Runtime binding, pointer changes and missing
  paths can invalidate this inference. A jump leaving the estimated range
  is a possible tail call.
* `--json decompile` includes blocks, instruction effects, control transfers,
  warnings, argument sources and an optional expression tree for small
  integer functions. `--json trace ... --code` includes pseudocode and
  argument sources for each selected function.

The default trace explores three call levels and at most 64 functions.
The function limit can be set from 1 through 1,024. Each graph is limited to
8,192 instructions. A trace has a budget of two million decoded instruction
visits and reverse lookup examines at most 100,000 candidates. Signature
propagation considers up to 256 functions including the root, with at most
131,072 additional instruction visits per decompilation. The argument pass
has 65,536 instruction visits per function and reports truncation. Missing
paths can also result from stripped metadata, inlining or a depth limit.

## Signatures and control flow

For each integer argument register, UDA tracks observed reads separately
from uncertainty. A wrapper forwards a callee's requirements only for
registers whose incoming values can still reach that call. A register
overwritten in the wrapper may supply a callee argument without becoming
a parameter of the wrapper. A work queue carries new reads, wider uses,
unresolved inputs and unsupported effects back to their callers. Each
register has a finite number of possible changes, even through recursion.
Missing targets keep their uncertainty. Uncertain arguments retain `...`.

The [Mach-O reader](../crates/uda-core/src/imports.rs) maps stubs to
indirect symbols and library ordinals using the [Mach-O loader definitions](https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/EXTERNAL_HEADERS/mach-o/loader.h).
For selected libSystem functions the [prototype table](../crates/uda-analysis/src/imports.rs)
requires both the library and the symbol to match. A trace can end at an
external declaration or start at one with `--callers`. Variadic declarations
describe the fixed prefix. JSON records prototype evidence alongside
argument sources.

Selected Rust runtime paths use mangled symbols and the [panic handler
contract](https://doc.rust-lang.org/reference/panic.html), [panic entry
points](https://raw.githubusercontent.com/rust-lang/rust/master/library/core/src/panicking.rs)
and [allocation handlers](https://raw.githubusercontent.com/rust-lang/rust/master/library/alloc/src/alloc.rs).
Hints for selected [formatter methods](https://doc.rust-lang.org/std/fmt/struct.Formatter.html)
also require three observed integer registers on ARM64 or System V x86-64.
These are compiler-dependent hints. [Rust type layout](https://doc.rust-lang.org/reference/type-layout.html)
alone cannot establish the machine calling convention.

The [non-return analysis](../crates/uda-analysis/src/termination.rs) checks
terminal calls and tail transfers against known non-returning endpoints.
For stripped ARM64 wrappers the search must close every dependency, reach
a known endpoint and find no normal return or unresolved jump. A cycle,
breakpoint or function boundary alone is insufficient. Each search visits
at most 32 callees and 1,024 instructions per callee, sharing a separate
4,096-instruction allowance per graph pass. JSON distinguishes inferred
non-returning sites with `inferred_no_return`.

The [ARM64 table pass](../crates/uda-analysis/src/tables.rs) accepts
unsigned byte and halfword entries scaled by four, and signed 32-bit byte
displacements. An unsigned bound must protect the dispatch, on either
branch edge. A comparison on a W register needs a zero-extended index or
evidence that the high half of the X register was cleared. Entries must be
read-only and every destination aligned and inside the estimated function.
A local `ADR` followed immediately by `BR` can also supply a successor.
The pass checks all earlier proofs again after each expansion. A new edge
that bypasses a guard or address computation invalidates the expansion.
Limits are 256 entries per table, 2,048 destinations per pass and four passes.

The printer groups repeated case targets and emits a shared continuation
once when all continuing arms reach it. A case that goes straight to the
join gets a `break`. Returning arms keep their own return. The
[loop pass](../crates/uda-analysis/src/structure/loops.rs) walks backward
from candidate back edges. A new loop needs a single entry and at most
one continuation. It reduces nested loops first, preserves work on each
edge and commits only if the entire body reduces. The remaining graph
uses [fallthroughs](../crates/uda-analysis/src/structure/layout.rs) where
the successor is the next block in the listing. Each other destination
keeps a label, including unresolved transfers.

Short-circuit conditions require
a single-entry second test with no statements or merge copies. Explicit
`BRK` stops keep the warning and render as traps. Other unresolved branches
remain visible. The frame pass tracks stack offsets through conditional
paths and requires consistent layouts at joins.

## Return values and stack locals

The [result pass](../crates/uda-analysis/src/results.rs) follows the integer
registers described by [AAPCS64](https://github.com/ARM-software/abi-aa/blob/main/aapcs64/aapcs64.rst#result-return)
and the [System V AMD64 ABI, section 3.2.3](https://student.cs.uwaterloo.ca/~cs350/F24/refs/amd64-abi.pdf#page=23).
These conventions guide inference. They cannot identify the original
source type.

* Some ARM64 compiler helpers return registers and a condition together.
  [Caller evidence](../crates/uda-analysis/src/callers/outlined.rs) requires
  at least two observed sites and a straight-line leaf of at most 11
  instructions with bounded caller-frame reads. The caller scan looks
  ahead up to ten sequential instructions. A register-only result needs a
  common read before overwrite. Flag consumers must agree on the predicate.
  This analysis currently runs on images with at most 1,024 names.
  The pseudocode lists implicit caller inputs and labels the tuple as
  `machine_results`. A `Projection` extracts each field from one invocation.
  The tuple records machine effects, including scratch writes, and does
  not establish a source-language return type.
* [Index bounds](../crates/uda-analysis/src/ssa/local_region/ranges.rs)
  widen at loop headers and narrow along unsigned comparison edges.
  Every access must fit in local storage including its full width. The
  [ordered stack proof](../crates/uda-analysis/src/ssa/local_region/ordered.rs)
  also handles parallel byte keys and eight-byte values. With a sentinel
  at index zero, strictly increasing keys from 0 through 64 permit at most
  65 more entries. Recovery requires disjoint storage and verified depth
  changes on push and pop paths. The local buffer retains memory operations.
  Unproved accesses keep the explicit frame.
* A function-wide two-word result needs a definition of X1 or RDX on every observed
  normal return and a caller that reads it before a clobber. A bounded
  search follows direct tail wrappers and simple call-and-return sequences.
  The SSA operation `Second` refers to the same call as the first result,
  so the printer can display `(result, result_hi) = f(...)` once.
* On Darwin ARM64 a producer can return zero in X0 on one path and
  define a full X1 payload on the others. UDA checks for an immediate
  zero test on X0, no consumption of the old X1 along the zero branch
  and a consumer of both words. It marks the producer call
  `guarded_second` and leaves the function-wide convention unchanged.
  With `split_guard`, the caller excludes the 64-bit sentinel -1 before
  forwarding the result to a terminal consumer. The consumer must test
  the original tag and ignore X1 on the zero path, including any nested
  calls. Other producer returns need a full-width X1 definition.
* For ARM64, the pass tracks copies of the incoming X8. Every normal path
  must write through it or forward it to a known output producer. The
  printer shows `out` separately. An explicit scalar definition can coexist
  with that buffer. JSON exposes `convention` and call-site `output_sources`.
* A word that depends on unspecified incoming state or on X0 after a
  buffer-only call can produce `unknown_entry_x8` or `unknown_after_call(x0)`.
  Diagnostics count these as an unspecified result word. A volatile input
  needed for other operations can still prevent SSA rendering.

The [stack pass](../crates/uda-analysis/src/ssa/stack.rs) normalises fixed
frame-pointer and stack-pointer accesses. It requires matching frame layouts
at joins, balanced saves and restores, disjoint writes and a reaching
definition on every incoming path. On ARM64 and System V x86-64 it can
extract bytes, halfwords and words inside a wider integer slot. A partial
overwrite, cross-slot read or missing definition prevents this substitution.
A spilled pointer within a straight-line leaf can instead retain a shared
byte buffer with explicit memory operations.

For ARM64 calls with bounded inputs, UDA can separate a contiguous
register save area from address-taken locals. This requires the standard
X29/X30 record, matching restores on every returning framed path and
consistent frame lifetime at joins. The allocation may occur on a cold
path or in two steps. A trap remains visible and needs no restore.

The local region is a shared byte buffer. Its size includes any padding.
Loads, stores and calls remain in order. The analysis checks SP and X29
offsets and follows register copies using offset ranges across branches.
Unknown indexing and accesses crossing into saves block this pass.
An aligned 64-bit spill can carry a local pointer across a branch.
All incoming paths must agree on which slots contain pointers. At a
join, UDA checks the full range of offsets against the local area.
A partial overwrite, overlapping reload or intervening call without
a register-only or read-only summary keeps the explicit frame.
Terminal argument records can still carry local addresses into a
nonreturning call. These checks assume ABI-conforming code.

For a shared return, the frame must be fully released and the remaining
code must be independent of the saved registers. A bounded walk checks
the successors. On System V x86-64, an entry push of RAX may reserve
space for a narrower local. Every retained read still needs a definition
independent of that push. Only a final pop to a disposable caller-saved
register can be discarded.

For an ARM64 leaf writing through X8, the largest end offset of a direct
store can bound a conditional output buffer. This requires an unchanged
result pointer and a known setup in the caller. The interval must fit
below the save area and avoid direct spill stores. The bound says nothing
about which bytes were initialized. Each load and store stays in memory.

The [storage printer](../crates/uda-analysis/src/ssa/print/storage.rs)
can overlay a byte buffer with aligned, nonoverlapping slot views. It
groups adjacent equal-width slots by offset and keeps address arithmetic
on the byte view. Mixed widths at one offset or overlapping direct
accesses retain raw memory operations. For an explicit frame, only the
range below the verified save area participates. Displaying these views
does not remove stores or change the SSA classification.

A callee that writes through a pointer can still leave an unexposed private
slot intact. UDA checks the callee body or a known fixed import signature
and rejects stack escapes. This proof never marks a callee as read-only. A new allocation
after releasing stack storage also prevents reusing those definitions.

In a straight-line caller, one proven contiguous output region can become
a local array. The indexed view requires aligned, same-width, single-use
loads covering the region exactly. Partial coverage can retain a byte
buffer and explicit loads. These are storage views, without inferred field
names. See the [printed examples](quality/results-example.txt) and
[measurements](quality.md#return-values-and-stack-locals).

## Indirect calls and virtual dispatch

The [Mach-O reader](../crates/uda-core/src/dispatch.rs) indexes local
64-bit rebases in `__DATA_CONST,__const`. It reads classic dyld rebase
opcodes and [chained fixups](https://raw.githubusercontent.com/apple-oss-distributions/dyld/main/include/mach-o/fixup-chains.h)
in formats 2 and 6. Binds, authenticated pointers and unrecognized formats
do not supply table entries. A pointer-sized integer alone is insufficient.
The existing linkage-slot reader remains a separate source of hypotheses.

The [forward pass](../crates/uda-analysis/src/pointers.rs) keeps a register
value only when all incoming paths agree. A pair of consecutive loads through
a receiver can suggest a table offset even without a known address. The
printer numbers slots from the address point used by the code. A slot label
does not establish a class, inheritance relationship or method prototype.

A forward ARM64 trace carries known function and table addresses between
functions. It tracks up to eight distinct input combinations per address,
then falls back to a generic context. Shortest-path filtering works on those
combinations before collapsing duplicate edges. With multiple receivers,
the trace can show several destinations and one generic body. Narrow the
path with `--to` and use `--code` or `--arguments` to inspect a specific
receiver. The library exposes the same operation via `decompile_in_trace`.

The signature pass follows up to eight forwarding sites per function and
five functions in depth under a separate 8,192-instruction budget. Each
edge carries only the argument registers still live at that instruction.
A shared signature requires agreement across invocations. When only one
context resolves, UDA keeps the corresponding reads at that call address
and leaves the wrapper signature open.

The ARM64 object pass follows aligned eight-byte callback spills and
verified table pointers inside the current allocation. It intersects
facts at joins and drops them on overlap, unknown stores, release or
intervening calls. A caller can pass known fields of a record by address
through wrappers. The pass tracks up to 64 spills and exports up to 32
fields at aligned offsets from 0 through 56. A returned function pointer
requires a known code address and agreement across returning exits.

The desktop, diagnostics and reverse lookup use a supplemental index with
a shared budget of 262,144 instruction visits and 16,384 contexts. It looks
up to five levels beyond a caller. Reverse traces are candidates and
recheck simple forwarding chains for incompatible receivers. Forward traces
from known callers give stronger path evidence.

## Object identities and field layouts

The [ARM64 transfer pass](../crates/uda-analysis/src/objects/flow.rs)
tracks incoming registers, frame offsets, allocation sites and call results.
A receiver carries its table address separately from its numerical value.
The analysis follows full-width copies and tracks which constructor writes
a verified table pointer into the first word. A factory can return that
object through a tail call. The supported allocator declarations include
Darwin libc++ scalar and array new and the corresponding delete functions.

Every predecessor must agree before a table survives a join. An overlapping
store, possible alias, unknown call, recognized destructor or opaque operation
can invalidate the evidence. A repeated virtual call can reuse a receiver
when the wrapper and resolved method preserve it. Symbol-backed C++ primary
vtables and matching method names allow a named class and `this`. A namespace
on a function pointer alone supplies neither. Stripped tables can still
support context-specific calls and anonymous `object_<address>` views.

The [type index](../crates/uda-analysis/src/objects/index.rs) links a
callee parameter to the value actually passed, even across register moves.
It propagates field requirements back through wrappers. Known import
declarations and SSA leaves provide signed, unsigned and pointer evidence.
A conflict stops refinement. Return forwarding requires a common source.
Guessed types never add arguments or close an incomplete call.

The printer requires a matching byte offset and access width. Anonymous
records need mixed access widths. Uniform accesses may be an array, and
overlapping widths suppress the record. A scaled index becomes an array
access when its scale equals the element size. Field names encode hexadecimal
byte offsets. The JSON keys `ssa.records` and `ssa.result_record` describe
inferred views. Each field records its offset, bits and read/write evidence.
Names derived from layouts describe storage shapes. Multiple source types
may share a shape. The field renderer retains the order of stores and uses
the memory pass below to decide when ordinary reads can be reused.

A session indexes up to 98,304 instructions for images with at most 4,096
functions. Larger images use cached neighbourhoods of up to 256 candidates
and 8,192 instructions each. A summary covers fewer than 512 instructions
and at most 96 blocks. After 12 rounds, unsettled dependencies are dropped.
Arbitrary memory aliases, secondary vtables, complete inheritance graphs,
source field names and runtime rebinding remain outside this pass.

## Expressions and local lifetimes

The [arithmetic pass](../crates/uda-analysis/src/ssa/simplify.rs) follows
copy propagation. It folds shifts and additions or subtractions of the
same value into constant multiplication when every required bit survives.
For example, a 32-bit shift followed by a 64-bit subtraction must keep
its truncation. Loads and calls retain their own SSA definitions.

The [printer](../crates/uda-analysis/src/ssa/print/locals.rs) traces live
values backward from their uses. A value consumed by an inlined expression
stays live until that expression is evaluated. A phi reads its sources on
incoming edges before parallel copies write the destination names. Compatible
integer definitions can share one declaration only if their live ranges
are disjoint. The pass skips captured outgoing arguments and split calls
and falls back to separate names if its traversal budget expires.
A join that only returns a phi can instead return each incoming value on
its own edge.

The [type pass](../crates/uda-analysis/src/ssa/types.rs) carries access
widths through constant offsets, matching scaled indices and both data
arms of conditional selections. It keeps the selector independent. A
generic pointer can acquire an observed access width. Conflicting access
widths leave the pointer generic. Propagation stops at incompatible widths.
See the [ARM64 fixtures](../crates/uda-analysis/tests/flow/expressions.rs).

## Memory SSA and expression recovery

After register SSA and fixed stack promotion, the [memory pass](../crates/uda-analysis/src/ssa/memory.rs)
tracks ordinary scalar accesses of 8, 16, 32 and 64 bits through an immutable
input or local buffer plus a constant byte offset. Arithmetic on a changing
loop pointer does not establish a fixed location. Different pointer parameters
may alias. Only disjoint ranges on the same base can bypass an intervening
store. A partial overlap invalidates the whole earlier value.

Each tracked range has a chain of definitions. An exact store supplies its
truncated value, and a previous read can supply another read. Missing values
propagate through transparent blocks, including loop back edges. When every
incoming path has a definition, an entry phi can select among their values.
Only merges needed by a replaced read are materialised. Trivial merges are
then removed. The pass considers up to 128 repeated ranges under a workload
limit of 131,072 block, edge and memory event visits per function.

Unknown calls, ordered operations, outgoing argument stores and unclassified
writes cut the chain. A direct, fully analysed read-only callee can preserve
it. ARM64 can also promote private nonescaping slots across such a call when
the callee has no stack inputs. The analysis assumes ordinary memory without
concurrent changes. Machine instructions alone may not identify volatile or
device accesses. Inspect the decoded instructions for access-by-access detail.

The [optimiser](../crates/uda-analysis/src/ssa/optimize.rs) shares identical
pure expressions inside a block, simplifies masks and folds width-preserving
copies after merges. The [printer](../crates/uda-analysis/src/ssa/print/expressions.rs)
follows single-use expressions back from unconditional uses. It keeps a
read explicit before a possible write, call or conditional use. A terminal
return-only phi can become returns on the incoming edges. If a switch has
work after its join, the shared continuation remains.

The original graph is available alongside SSA. The optional JSON
`ssa.memory` object counts replacements from a same-block store,
a same-block read or a definition reaching block entry. The last count
includes entries with only one predecessor. See the [worked trace](quality/memory-trace.txt)
and [benchmark](quality.md#side-by-side-comparison).

## Invocation-specific argument recovery

On Darwin ARM64 the [boundary pass](../crates/uda-analysis/src/callers/boundary.rs)
traces possible incoming arguments back through direct calls. A suffix
bound requires four independent callers with a common prepared prefix and
clobbered higher registers. A possible intervening write, a cycle or an
unexplained live predecessor prevents that inference. A separate rule
recognizes three or more matching tail adapters that expand a record and
context into two adjacent words and a context register. These caller
observations apply to the invocation only. UDA can still show an ellipsis
in the enclosing function header.

The [frame walk](../crates/uda-analysis/src/ssa/local_region.rs) checks
whether the callee can read incoming stack arguments. A fresh aligned
SP-relative operand can rule out a tagged path after a bit-zero test,
including a test on a register copy. The check retains caller stores.
It does not imply that a callee is pure or that a pointer argument is
read-only. If a local pointer is stored in a record before the final
call, UDA can retain the record when only a matched epilogue follows.

[Return and call examples](quality/calls-example.txt) show the difference
between an unknown destination and an unknown argument list. On ARM64
Darwin the [loader header](https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/EXTERNAL_HEADERS/mach-o/loader.h)
describes a table of thread-local variable descriptors. The
[pointer pass](../crates/uda-analysis/src/pointers.rs) requires a complete
aligned entry, a constant descriptor in X0 and an indirect call through the
immediately preceding load of its first word. The lookup consumes X0 and
returns a pointer. UDA preserves X1 through X15 across that call following
[dyld's helper](https://raw.githubusercontent.com/apple-oss-distributions/dyld/main/libdyld/threadLocalHelpers.s).
A concrete runtime code address is unnecessary. A mutable pointer read,
misaligned descriptor or mismatched call register fails this recognition.

The [register solver](../crates/uda-analysis/src/render.rs) propagates
read widths through forwarding edges as well as observed and uncertain
register sets. A write stops forwarding that register. Unknown effects
and unavailable code limit the conclusions the caller can draw.

For ARM64 direct calls with observed inputs, [argument recovery](../crates/uda-analysis/src/arguments.rs)
can exclude additional X2 through X7 inputs when every reaching definition
is a call clobber. The rule leaves X0 and X1 available for possible return
values. It rejects unsupported dependencies, incomplete searches, extra
writes, unverified observed inputs and potential outgoing stack setup.
This is an inference under the ordinary ABI. Handwritten functions and
private calling conventions may preserve additional registers.

For Darwin `open` without `O_CREAT` and the `fcntl` getters `F_GETFD`,
`F_GETFL` and `F_GETOWN`, a unique immediate flag write can establish that
no optional argument is needed. See the [Darwin constants](https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/bsd/sys/fcntl.h)
and [open manual](https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/bsd/man/man2/open.2).
The declaration stays variadic. Both forms of local inference are visible
in `trace --arguments` and JSON `site_evidence`. They cannot promote stack
memory across the call or narrow a different invocation.

## Partial SSA and argument evidence

For a direct call with an uncertain signature, UDA carries observed inputs
and possible inputs separately through SSA. A possible input keeps its
reaching definition live without adding it to the list of proven reads.
The call stays at its original instruction and kills volatile register
values. An uncertain call invalidates tracked memory values. Stack promotion across a
partial call is disabled. The renderer can keep an unresolved ARM64
register callback as a function pointer when its value is available.
An unresolved jump or a missing block still prevents this transformation.

**Partial SSA** covers incomplete calls, explicit ARM64 frames, unspecified
results and unresolved register values. `unknown_after_call(x1, address)`
identifies a value made unavailable by that call. JSON marks the SSA
value with `clobbered`. `unknown_entry_x19` denotes unproven incoming
state outside a frame. Neither marker adds an ABI parameter.
`unknown_condition` keeps a branch visible when its condition cannot be
reconstructed. Other unknown values and unsupported transfers can still
require the register listing.
A question mark after a register marks tentative setup. For direct calls,
two callers must agree on a width. For unknown ARM64 callbacks, UDA can
show a consecutive prefix of registers written in the last 12 instructions
on every incoming path. It excludes the callback pointer, stops at gaps
and retains the ellipsis. The JSON field `callback_load` and CLI
`trace --arguments` show the source instructions and common displacement
when all reaching definitions agree. A displacement alone cannot identify
the table or function. For tentative arguments in packed read-only data
UDA displays a UTF-8 slice only with a consecutive constant byte count
between 1 and 4,096. This interpretation remains tentative. JSON separates `callback_setup` from
`corroborated` and from observed `arguments`. An
ellipsis in a header means the function may have additional inputs.

The [caller pass](../crates/uda-analysis/src/callers.rs) checks up to 12
preceding instructions in the same block, stopping at calls and opaque
effects. Direct calls and tail transfers count as observations.
Two distinct non-recursive callers must agree on a register's setup width.
A missing write supplies no width evidence. An extra argument hint also needs an unbroken
prefix and a unique reaching write at the selected site. Contradictory
widths suppress the hint. UDA records `read_width` and `caller_width`
independently. A repeated pointer use within eight instructions of a
call can refine an unknown result. The pass follows full-width copies in
the same block and stops on overwrites or unknown effects. Discarding a result cannot prove a void return.

On ARM64 the index also searches predecessors for reaching writes,
with budgets of 65,536 register visits and 16,384 stack visits per
function in the caller index. Inconsistent widths suppress the hint.
The session index propagates setup widths through unchanged incoming
registers. Result observations travel from consumers through wrappers
that return the callee result unchanged. A work queue revisits changed
facts until they settle. It retains the original witness identity so a
cycle cannot corroborate itself. On large images each new graph seeds
the queue with its own address and the targets it calls.

For a single-block wrapper consisting of register copies and a direct
tail transfer, two other callers can support an inferred argument count.
Other direct callees require three other callers and consistent widths
for the entire prefix. Each must freshly write at least two consecutive argument
registers and show call clobbers for every remaining register on all
incoming paths. Higher-register writes, inconsistent bounds, possible
outgoing stack data and unsupported dependencies block inference.
A verified tail release places local stores below the outgoing SP.
The selected call must independently supply the observed prefix.
UDA marks the result in pseudocode and `site_evidence`. The wrapper's
own signature stays open. This inference assumes a consistent calling
convention across the observed callers.

On Darwin ARM64, a framed caller can keep private objects above SP
while preparing a call. UDA records qualifying store addresses in
`private_stores`. It looks for a path from the store to a use of the
object's base address as a direct call input before an overlapping write
or frame change. The address must reach that call within 12 instructions.
An offset of zero, an unverified frame or a detected indirect stack write
blocks this exemption. The inference concerns argument counting only.
It preserves the stores and cannot supply independent caller evidence.
An address use on one path does not prove the object is private on all paths.

For up to 1,024 function candidates a session builds the index once with
at most 96,000 instruction visits. The per-candidate limit is 4,096 on
ARM64 and 2,048 on x86-64. On larger files
the desktop supplies observations during background indexing, so hints
may change as analysis progresses. The index tracks up to 100,000 targets.
Large standalone CLI runs do not perform a second whole-image scan.
The backward searches for observed and possible inputs each have a
65,536-visit budget per function.

### Forwarding through conditional paths

For ARM64 Mach-O, the [dependency pass](../crates/uda-analysis/src/render/dependencies.rs)
keeps a register mask per calling instruction. It can select a callee's
entry zero test from an immediate definition in the preceding 16
instructions of the caller's block. The test must read the unchanged
register. The pass distinguishes W and X widths, rejects entry back
edges and limits selected-path walks to 16,384 instructions per request.
It unions calls to the same destination only after applying each site's
mask. A reverse work queue then carries remaining uncertainties back
through forwarding functions and cycles. The caller keeps all observed
reads. The callee retains its unrestricted signature.

A second pass estimates counts from four or more distinct callers with
matching clobber bounds. Neither the requesting function nor the
forwarding function can count as a witness. A higher-register write or
a conflicting count blocks agreement. Returning functions other than
register shuffles also need consistent widths. This inference affects
only the observed call, carries a pseudocode comment and cannot clear
the generic header or authorize stack promotion. The selected site must
have usable input sources and no possible outgoing stack setup.

At a join immediately before a final ARM64 direct call, UDA checks
whether the preceding call independently satisfies the existing
nonreturn proof. A proven terminal branch no longer contributes an
unavailable register to the other branch.

### Dispatch argument inference

On Darwin ARM64, UDA can infer a register count for a direct call
whose callee performs unresolved indirect dispatch. Four other caller
functions must independently write the same contiguous prefix. Repeated
calls in one function count once. The inference concerns register count,
so mixed 32-bit and 64-bit setups do not establish a common type. A
conflicting bounded count, unsupported reads in the missing registers,
unresolved stack setup or a detected store through a stack alias blocks
the inference. A forwarded width is checked on the current caller's
live edges. This assumes a consistent calling convention.

For a short tail adapter, loading a callback address into Xn kills the
incoming value of Xn. UDA can promote freshly supplied lower registers
from possible to inferred arguments when three other callers also bound
the prefix with clobbers. The SSA builder uses the site argument order.
The listing labels the inference, and the global signature remains open.

Two fixed-layout exceptions to the outgoing stack check apply to this
inference. A tag and an adjacent payload can form one local record
when X0 points to the payload and two other callers show the same tag
at distinct positive offsets. A contiguous record can also begin at SP
when the caller passes its base in X0 and reads back a non-leading field
immediately after the call. Both cases require frame checks, preserve the
stores and leave unrelated stack writes subject to the ordinary check.

### Caller storage and saved results on ARM64

The [outlined helper pass](../crates/uda-analysis/src/callers/outlined.rs)
checks short, single-block helpers against observed direct callers in
images with at most 1,024 functions. Two or more sites must supply a live
allocation. At joins the pass intersects register definitions and uses the
smallest available local region. Tail transfers supply no allocation evidence.
The listing marks these inputs as `caller_sp` or `caller_x19` through
`caller_x28`. They appear in SSA separately from ordinary ABI parameters.
The pass does not assign a caller's stack contents or infer source names.

The [saved result analysis](../crates/uda-analysis/src/ssa/local_region/output.rs)
recognizes an X8 pointer copied to a saved register in a conventional
frame. It checks constant store offsets, access widths, nested calls,
and epilogues. A derived address that escapes the analysis blocks the
bound. The upper limit permits a local buffer only when it fits below
the caller's saved registers. Conditional writes leave holes possible.

For a conditional branch after a frame restore, both continuations must
be independent of the restored registers. A separate local-region check
can retain store-only memory when the simpler save analysis leaves the
stack adjustment visible.

### Adjacent failure paths

ARM64 direct calls in the last 256 bytes of a function can trigger a
bounded [termination check](../crates/uda-analysis/src/termination.rs).
The position only selects candidates. A closed chain of terminal
dependencies must lead to a known non-returning endpoint. A normal return,
an unexplained trap or an incomplete proof keeps fallthrough. Separate
instruction budgets protect checks at ordinary exits. Branches targeting
later blocks still reach them independently. Exception handlers need
separate unwind information and are outside this normal-flow analysis.

### Indirect call evidence on Apple ARM64

The [candidate index](../crates/uda-analysis/src/pointers/candidates.rs)
collects contextual dispatch observations and matches short global setters
to getters of the same slot. Only verified table entries pointing to local
code supply destinations. The JSON field `candidates`, pseudocode and
`trace --arguments` expose the sorted possibilities. Mutable globals can
change. The indirect expression and graph warning remain visible.

The index scans up to 96,000 root instructions on small images. Above
1,024 functions it examines nearby callers in a 4 KiB window with a
2,048-instruction root budget. These local observations supply hints only.
The cache retains up to 16 windows per session.

[Callback argument inference](../crates/uda-analysis/src/render/callbacks.rs)
requires consecutive fresh writes on every incoming path and a check for
outgoing stack data. For candidate-based inference every observed leaf
must read the same prefix. With no candidates, separate checks recognize
a length-delimited constant string with clobbered higher registers or a
guarded cleanup followed by size and alignment loads for the same receiver.
The reason is recorded in `site_evidence`. The inferred arguments apply
only to this instruction. An inferred argument count cannot establish the
destination or the caller's complete signature.

Thread-local calls use a separate rule. The descriptor in X0 must match
the verified descriptor from which the thunk was loaded. Copies of the
thunk are tracked within a block and invalidated on overwrites.

### Indexed buffers and callback records

The [indexed buffer pass](../crates/uda-analysis/src/ssa/local_region/indexed.rs)
tracks frame offsets, constants and unsigned upper bounds separately on
each path. A shrinking input can bound a loop that fills a buffer backward.
For one ordinary call, the pointer and length must describe exactly the
contiguous bytes initialized on that path. Unproven offsets, repeated
writes, accesses into saved registers and exhausted budgets stop recovery.
The pass checks at most 256 instructions per graph and 4,096 instruction
visits, with at most 64 pending paths and 4,096 local bytes. It preserves
the indexed stores in SSA.

The [receiver analysis](../crates/uda-analysis/src/objects/flow.rs) tracks
full-width spilled pointers and one level of nested callback fields.
It passes concrete callback addresses across calls without exposing the
numeric address of a caller's stack. Partial overwrites, unknown stores
and disagreements at joins discard the affected facts. A wrapper can
propagate an inferred register bound when other callers support it.
Both the wrapper and the requesting caller are excluded from voting.

The reverse index evaluates up to eight predecessors separately at a
join. Competing destinations remain candidates. A shorter route can
revisit a context first seen at the depth limit.

## ARM64 instruction effects

[Ordered memory operations](../crates/uda-analysis/src/ordered.rs) carry a
width, ordering and operands. [Fetch-add](https://www.scs.stanford.edu/~zyedidia/arm64/ldadd.html),
[exchange](https://www.scs.stanford.edu/~zyedidia/arm64/swp.html) and
[compare-exchange](https://www.scs.stanford.edu/~zyedidia/arm64/cas.html)
each use one effect and return the old memory value. A discarded result
still leaves the operation in place. The printer distinguishes acquire,
release and [RCpc acquire](https://www.scs.stanford.edu/~zyedidia/arm64/ldapr.html).
Barriers remain separate statements. These are UDA intrinsics.

The [SIMD lifter](../crates/uda-analysis/src/simd.rs) keeps 128-bit
transfers and labels integer operations by lane count and width. It
distinguishes [variable shifts](https://www.scs.stanford.edu/~zyedidia/arm64/ushl_advsimd.html),
[widening](https://www.scs.stanford.edu/~zyedidia/arm64/ushll_advsimd.html),
[narrowing](https://www.scs.stanford.edu/~zyedidia/arm64/shrn_advsimd.html),
[interleaving](https://www.scs.stanford.edu/~zyedidia/arm64/zip1_advsimd.html)
and [structure loads](https://www.scs.stanford.edu/~zyedidia/arm64/ld4_advsimd_mult.html).
Only explicitly matched operand shapes qualify. Scalar bit moves keep the
bits unchanged. Floating-point conversions such as `SCVTF` remain opaque.
High-half products and [signed](https://www.scs.stanford.edu/~zyedidia/arm64/sdiv.html)
and [unsigned](https://www.scs.stanford.edu/~zyedidia/arm64/udiv.html)
division retain their machine widths.

## Incoming stack parameters

Fixed ARM64 stack parameters require evidence for all eight integer
argument registers and up to eight consecutive 64-bit slots starting at
the entry stack pointer. The SSA stack walk handles frame-relative
accesses, branches with consistent layouts and calls whose effects pass
its memory checks. Holes, writes into the incoming slots, escapes and
mixed widths prevent promotion. The caller must have a validated frame
and matching outgoing stores. Independent register setup can separate
those stores. A missing store leaves the argument list partial. The [example](quality/partial-signatures.txt)
shows both sides of a ten-argument call.

## String arguments

For each inferred integer argument, the analysis tracks constant register
values up to the call instruction. At a join, predecessors must agree. Calls
invalidate volatile registers and opaque instructions clear the known values.
Optimized SSA can also supply a constant after a stack slot is promoted.
The register and SSA renderers share the resulting call-site records.
A partial signature retains its trailing `...`. See the
[compiled Mach-O example](desktop-literals.png).

When two arms of an if/else prepare different strings for one shared
call, UDA can print a call in each arm. The join must start with a direct
call or constant argument setup leading to one. Both paths must resolve
every inferred argument. The graph and call count still contain a single
site. The `via` annotation identifies the incoming block before the shared
call address. In JSON, `branch_literals` maps predecessor addresses to
registers and their individual strings. See the [ARM64 example](desktop-branches.png).

The [ARM64 predicate builder](../crates/uda-analysis/src/ssa/nzcv.rs) handles
all 14 conditional predicates for supported add, subtract and logical flag
producers. [CCMP](https://www.scs.stanford.edu/~zyedidia/arm64/ccmp_imm.html)
and [CCMN](https://www.scs.stanford.edu/~zyedidia/arm64/ccmn_imm.html)
read the old condition before selecting the new arithmetic flags or the
encoded fallback. Reads and writes of [NZCV](https://www.df.lth.se/~getz/ARM/SysReg/AArch64-nzcv.html)
preserve the four bits through an integer register. Missing producers can
still require a register listing.
The register listing retains stack writes when their role as arguments is
uncertain. It hides balanced saves and restores only when it can keep
those writes separate from the saved registers.

For ARM64 Mach-O, both renderers can infer outgoing arguments using
[Apple’s calling convention](https://developer.apple.com/documentation/xcode/writing-arm64-code-for-apple-platforms).
It looks for a narrow format string in the last known register of a
partial direct call and consecutive 8-byte stores starting at the stack
pointer. The format must describe up to eight integer, string or pointer
arguments. Both incoming paths of a split call must qualify. Each
`stack_arguments` entry records its predecessor, store address, slot offset,
source register and inferred type. SSA captures the source at the store
before later setup can overwrite it. See the [sample output](quality/partial-messages.txt)
and [local fixture](../crates/uda-analysis/tests/fixtures/format_calls.s).

The format is a heuristic. A custom formatter could interpret it differently.
The original stores remain available in the graph. Each `*` width or
precision consumes a separate integer slot before the value. Positional
arguments, wide strings, floating-point conversions, overlapping slots and unverified
frames leave the stores in the listing. A warning and trailing `...`
remain when UDA infers variadic arguments from a format.

The SSA printer can form a `switch` from three or more distinct equality
tests on the same value and width. Branch arms need unique incoming edges
and either terminal exits or a common continuation. A chain of conditional
selects returning a value can also form a switch. A jump through a table
with unknown destinations remains unresolved.

The reader starts at the exact virtual address, including a pointer to
a suffix. It requires a terminator within the same read-only section and
within 4,096 bytes. It accepts UTF-8 and recognizable little-endian UTF-16.
In generic data it requires two narrow characters or three wide units with
a recognizable wide prefix. Text detection is heuristic. An integer equal
to a string address can look like a pointer, and short strings can be missed.
Unknown argument registers, writable buffers and runtime-built text cannot
be reliably reconstructed by this pass.

In JSON, `call_inputs[].arguments[]` keeps the register and source records,
with optional `value` for known bits and `literal` for the decoded address,
text and wide flag. The CLI's `trace --arguments` displays the string
and its address alongside the source instruction.

## Evidence and limitations

The [quality benchmark](quality.md) exercises register and stack SSA,
typed function bodies, pointer accesses and cross-function calls. It runs
alongside the earlier expression and tracing tests described below.

The [compiler tests](../crates/uda-cli/tests/decompile.rs) build
[ledger.rs](../crates/uda-analysis/examples/ledger.rs) from source. They check
both call directions, repeated sites, the loop and the unresolved callback.
On macOS they repeat the search by address after stripping local names.
A separate test evaluates the recovered expression for `adjust` against the
original Rust function over 100 input pairs at each of optimization levels
0 and 2. These checks cover the threshold, negatives and wrapping extremes.
They check one function's returned value. They do not establish equivalence
of arbitrary programs or of the printed pseudocode.

The [instruction fixtures](../crates/uda-analysis/tests/analysis.rs) cover
ARM64 and x86-64, including a Win64 PE, joins, recursion, register clobbers,
unknown flags, address bounds and truncated instructions.

To measure gaps across the entire linked sample, including Rust runtime code,
run the following after building the example.

```sh
cargo run --locked -p uda-analysis --example coverage -- target/ledger
```

The [linked sample report](quality/ledger-instructions.json) includes all 585
candidates and separates graph warnings from rendering issues. The
[quality notes](quality.md) describe how to reproduce and interpret it.

## Next engineering milestones

1. **Control flow.** Extend table recovery to absolute pointers and other
   architectures. Recover split functions. Measure missing and extra edges on stripped
   and unstripped builds. Keep unresolved destinations visible.
2. **Values and types.** Extend stack recovery to mixed-width arguments,
   memory aliases, mixed floating-point and integer returns and aggregate fields.
   Verify against compiled functions with known values at each join.
   Currently input and return registers are hypotheses. Void functions,
   variadic calls and multiple return values can be misrepresented.
3. **Instruction coverage.** Extend flags, floating point, vector arithmetic
   and exception handling. The ARM64 vector pass handles selected
   integer operations and memory transfers. Keep unmodeled effects as assembly barriers.
4. **Structure.** Expand the current single-entry region reductions using
   dominators and postdominators. Test that the original reachable exits
   survive every transformation. See [Schwartz et al. on semantics-preserving
   structuring](https://www.usenix.org/conference/usenixsecurity13/technical-sessions/presentation/schwartz).
   Keep labels when the transformation cannot be justified.
5. **Comparison.** Expand the first versioned Rust corpus to other compilers
   and ABIs. Add blind readability checks and direct validation of the printed
   program alongside the existing tests of the SSA representation. Runtime
   execution tracing remains separate work.

## Stripped x86-64 ELF and native C recovery

The loader reads little-endian x86-64 ELF frame description entries using
gimli. It only accepts nonempty, nonoverlapping intervals wholly inside
`.text`. Explicit function sizes take precedence. A record can cover a
fragment, so a missing continuation alone does not establish a nonreturning
call. The bounded call walk still needs a recognized terminating endpoint.
An apparent cycle around a shared error handler can only supply another
direct dependency. It cannot serve as that endpoint.

On SysV, the scalar C exporter recognizes the conditional spill of the eight
vector argument registers into a contiguous stack area. The external
`uda_sysv_save_xmm_if_al` helper models the conditional stores using the
incoming low byte of RAX. It does not infer a complete variadic signature.
Direct libc string results stored immediately to nonaliased frame slots
can recover a `char *` declaration. A conflicting store vetoes the type.
The C exporter keeps arithmetic uses in the original register width.

Thumb R7 locals are measured from the top of a fixed allocation. i386
positive EBP offsets identify stack inputs, and direct dereferences of
reloaded arguments contribute pointer widths. An outgoing area can overlap
negative locals, so private slots stay explicit when necessary. General
stack pointer arithmetic and escaped frames still limit reconstruction.

The Thumb lifter models signed and unsigned integer division, register bit
transfers, and selected single-precision VFP conversions, multiplication
and division. External floating-point helpers have raw register-bit inputs
and outputs. The C listing does not simulate exception flags, dynamic
rounding modes or overlapping S/D register views. Unsupported instructions
remain explicit.

The native C decision passes operate on structured lines. They handle
bounded nested failure arms, boolean materialization, terminal polling
loops and short-circuit conditions. Tests cover alternate labels, nested
breaks, repeated loads, conditional cleanup and continues. Their coverage
depends on the renderer's format. The raw instruction graph remains available
for comparison.

## ARM64 and SSE floating-point listings

The [register lifter](../crates/uda-analysis/src/fp.rs) represents floating-point values as bit patterns. Arithmetic reinterprets the active bits at the operand width. For example, an ARM64 scalar multiply can read the low 32 bits of two SIMD registers, multiply two single-precision values and replace the destination. A legacy SSE scalar multiply preserves the inactive bits. This distinction matters when a packed operation subsequently reads the same destination.

The listing uses `fp_add32` for a scalar operation and `fp_add4x32` for four single-precision lanes. `fp_bits32` and `fp_value32` cross the boundary between a typed parameter or result and its register representation. The [GNU C11 exporter](../crates/uda-analysis/src/c/floating.rs) implements bit reinterpretation with unions, vector operations with compiler vector types and fused arithmetic with FMA builtins. GCC and Clang builds may need the math library at link time. Compile with implicit contraction disabled when checking separate multiplies and adds.

The comparison representation has independent bits for less, equal, greater and unordered. Branch tests select the applicable bits for the architecture. For example, x86 equality after UCOMISS also accepts unordered. ARM64 equality after FCMP rejects unordered. FCCMP can supply any of 16 literal flag combinations on the skipped path. The conditional mask contains an additional bit for each combination and shares the integer NZCV truth table.

Pure register leaves can infer scalar parameters and results. Packed leaves use raw integer bit carriers. General register listings with calls or multiple paths keep uncertainty visible. A register listing can still lack a vector return or have integer-only call evidence. An unresolved entry register in C is an external dependency. Successful parsing does not imply a linkable function. New vector instructions bypass scalar expression folding and scalar SSA when those passes cannot preserve lane semantics.

[Evaluation and limitations](../benchmarks/fourth/README.md) · [Controlled numerical fixtures](../benchmarks/fourth/fixtures.py)

## Scalar floating-point SSA

The [scalar FP pass](../crates/uda-analysis/src/fp/propagate.rs) handles homogeneous single- or double-precision register computations on ARM64 and System V x86-64. It numbers writes before resolving reads. At a join it walks backward through the predecessors to find the versions of each live register. It can follow loop backedges because each pending merge has an identity before the walk reaches its inputs. A cycle fed by one external definition collapses to that definition. Other merges become parallel copies on the incoming edges, splitting the edge where necessary.

For example, a branch choosing a sum or a difference followed by a square can produce the following listing.

```c
float example(float input0, float input1) {
    float joined1;
    if (input0 < input1) {
        joined1 = (input0 + input1);
    } else {
        joined1 = (input0 - input1);
    }
    return (joined1 * joined1);
}
```

The CLI flag `--ssa` shows the incoming block addresses and values for each surviving phi before these copies are inserted. The library method `Decompilation::ssa_listing()` serves both SSA representations. `Decompilation::ssa` still contains only the general-purpose SSA representation. The desktop recognizes `FloatingSsa` as a distinct rendering.

The pass keeps multi-use expressions in temporaries and inlines short, single-use scalar computations. It preserves operand order and explicit fused operations. Comparison operands refer to the versions at compare time, including when a select overwrites one of the input registers. In mixed register listings the immediate consumer of a floating-point comparison can directly test its operands. Tests that include unordered outcomes use an explicit negation or an unordered predicate.

A supported scalar function must have no calls or memory effects and use a single floating-point width. The pass declines functions with incomplete graphs, backedges into the entry block, unsupported operations, unrecognised input positions or more than 96 blocks or 512 instructions. The general register renderer handles mixed-width or packed uses and preserves upper lanes on partial SSE writes. The scalar signature remains an inference. An unknown caller could interpret the returned register differently.

The control-flow reducer also factors identical entry and latch tests into one loop header when all incoming edges agree on the predicate and exit. Prefix operations stay on their original edges. The C export can combine a boolean join with an immediate test, keeping a conditional load or call on the short-circuit path. It requires a private boolean with no other uses.

[Replay results and limitations](../benchmarks/ssa/README.md) · [SSA test generator](../benchmarks/ssa/fixtures.py) · [Generated C examples](../benchmarks/ssa/flow-output.c)

## Conditional exits and shared comparisons

The register renderer follows a floating-point compare through up to eight single-instruction conditional blocks. Each intermediate test must have one incoming edge, no effects and a destination in common with the preceding branch. The renderer tracks which of less, equal, greater and unordered reach each final edge. For example, an x86 jump on parity followed by a jump on inequality to the same destination becomes a single inequality. The unordered case still takes that edge. Shared targets, entry blocks and three-way decisions keep their separate tests. The machine graph remains available for inspection.

The [late control-flow pass](../crates/uda-analysis/src/structure/reconstruct.rs) works on UDA's generated lines before C layout. It recognizes returning switch arms, status guards, pointer chains and loops with matching entry and latch conditions. The native listing and C exporter share the loop and terminal-branch logic. The C exporter can additionally express both alternatives of a nullable result at its inferred width, sink a repeated private spill, initialize independent join values before a guard and turn an equal or unequal floating-point selection into a guarded update. A narrowing write still clears the upper lanes when required.

A shifted loop counter can be tested before entering the loop if the original entry check excludes zero and the original shift and latch compute exactly the same continuation test. This requires unsigned operands and a dead final induction value. A loop exit that still reads its previous pointer must keep the original test before updating it.

The pass skips listings with residual jumps or existing switches, non-ASCII text and listings above 180,000 bytes. Unrecognized formatting can leave a low-level construct intact. These reductions depend on the generated syntax and inferred types. They do not establish the original source types or prove equivalence for arbitrary programs.

[Control-flow evaluation](../benchmarks/control/README.md) · [Execution tests](../crates/uda-analysis/src/structure/reconstruct/tests.rs)

### Copy lengths and square-root fallback paths

The [bounded-copy pass](../crates/uda-analysis/src/structure/reconstruct/bounds.rs) recognizes a private unsigned length computed from a difference and a limit. The operand order of both the comparison and the selection must establish a minimum. If the empty arm only writes zero to the output and returns the same constant, it can return early. When both paths originally reach the copy, the copy stays outside the guard, including when its length is zero. The cursor update stays after the copy. A length whose address escapes or a difference with additional uses prevents this reduction.

The [square-root pass](../crates/uda-analysis/src/fp/math_tail.rs) checks for a scalar hardware operation and a matching imported `sqrt` or `sqrtf` tail call on AArch64 or System V x86-64. One form sends an unordered speculative result to the library. Another sends negative arguments there. The predicate, argument source, operation width, return register, stack adjustments and effects on the two arms must agree with a supported form. The decompiler uses a simplified graph for scalar SSA and rendering. The original graph and tail site remain available for navigation, and any incomplete raw argument information remains marked.

This interpretation assumes ordinary system math library behavior. It does not establish identical NaN payloads, exception timing, floating-point environment effects or `errno` in every build. Mixed register code can retain lower-level expressions.

For example, an AArch64 single-precision routine previously returned `x0` on the hardware path after writing the result to `v0`. The recovered listing now reads

```c
f32 sub_400d04(f32 input0) {
    return fp_scalar_sqrtf(input0);
}
```

## Recovering shared exits

UDA sometimes uses a single-pass `do` block to model several branches that meet at the same instruction. In this representation both `break` and `continue` transfer to the instruction after the block. A real loop can have different destinations for those two statements.

The [interval pass](../crates/uda-analysis/src/structure/reconstruct/interval.rs) works on generated statements before long lines are wrapped. It recognizes a contiguous group of guards that all skip the same suffix. It keeps short-circuit evaluation and leaves the suffix inside the conditional. For example, the following block

```c
do {
    if (invalid(x)) break;
    if (cancelled(x)) continue;
    result = read_value(x);
} while (0);
```

can be printed as

```c
if (!invalid(x) && !cancelled(x)) {
    result = read_value(x);
}
```

A second form has work on both paths. An arm ending in a break can become the first arm of an if/else, with the remaining work in the other arm. Nested loops and switches are excluded from this transformation to avoid changing the target of a transfer. The native pass also excludes declarations and labels.

The C exporter can additionally specialize a short terminal continuation. It copies the return and any accepted restore statements to explicit exit edges, preserving their order. A copy with declarations needs a private scope when a later path reaches the original restore. A transfer with a single labelled failure edge can also be expressed as a conditional check. Assignments needed by the check remain on the original conditional path. The pass limits the size of duplicated code and avoids moving bindings that affect a returned value.

These are reductions over UDA's generated syntax. They leave the underlying machine graph and instruction addresses intact. They can increase line count by making cleanup visible on more than one path. [Execution and scope tests](../crates/uda-analysis/src/structure/reconstruct/tests.rs) cover conditional calls, cleanup, shared labels and nested alternatives.

## Dominating guards and scalar values

The [SSA path pass](../crates/uda-analysis/src/ssa/paths.rs) runs before type inference. It reuses the region builder's dominator solver. For a conditional edge to prove a later predicate, the branch must dominate the later block and the relevant successor must dominate that block with a single incoming predecessor. Facts refer to SSA identities and comparison widths. A new definition of a register cannot inherit a proof about its old value.

For example, on the fallthrough of a signed test `a < b`, the condition `b > a` is false. An unsigned test of the same operands can still be true. The pass models comparisons between two values as sets of possible orderings, with the order reversed when operands swap. For constant bounds it uses closed intervals, flipping the sign bit for signed order. Unknown comparisons stay in the output. Signed comparisons retain explicit casts because the C exporter can use unsigned words for the underlying registers.

After folding a branch, the pass traverses the remaining graph, removes dead blocks and drops phi inputs for eliminated edges. Distinct definitions with the same constant bit pattern can become a block-entry constant. Expression reuse requires a dominating definition and equal result width. The pass excludes memory reads and calls from expression numbering and leaves simple predicates and unit steps visible for loop reconstruction. The original machine graph stays intact.

The pass is bounded to four rounds, 256 blocks and 4,096 SSA values. It skips graphs with unknown indirect exits, missing targets, unreachable blocks or a non-leading entry. The [guard checks](../benchmarks/ir7/guards.py) exercise signed, unsigned and mixed comparisons on both architectures.

## Interior pointers and wide arithmetic

[ARM64 argument tracing](../crates/uda-analysis/src/callers/types.rs) follows copies, constant additions and subtractions of up to 4,096 bytes per step, and conditional selections with a common parent. A dereference of a field supplies pointer evidence for the base. Its width describes the field and does not determine the parent object's element width.

For x86 one-operand 32-bit and 64-bit multiply and divide, UDA preserves the implicit low and high registers and snapshots operands before publishing results. A divide can fault even when its quotient and remainder are dead. The [exported helper](../crates/uda-analysis/src/c/wide.rs) checks the divisor and quotient range, using unsigned magnitudes for signed division. Each function emits one implementation per required width and signedness. A trap preserves abrupt termination, with no guarantee of the same OS signal or exception context. Graph scores for a caller do not measure the internals of an out-of-line helper. The [arithmetic fixtures](../benchmarks/ir7/wide/run.sh) check normal results and intercept the trap to verify exceptional paths.

## Conditional setup and shared exits

The [branch pass](../crates/uda-analysis/src/c/branches.rs) works on structured C before line wrapping. It recognizes single-entry regions with the same failure destination. A nested probe can run in the right operand of a short-circuit test. When the probe needs several assignments, the comma operator preserves their order. Hoisting a declaration is permitted only for an unambiguous scalar name. Its initializer still runs on the original edge. Error returns that pass through an identifier keep their separate check.

A jump over a fallback can become an if/else when the only incoming transfer skips one assignment. The pass can instead copy a bounded return sequence onto the success path. It also recognizes loop entry guards and integer bounds, keeping the cast on the compared operand. It leaves indirect control flow and switch regions to earlier passes.

A field load following a conditional call may refresh a previously loaded pointer. The pass can place that refresh on the common success path when it finds the same nonvolatile read on entry and no intervening writes, calls or base changes on the bypass. This can reread the word on the bypass. It assumes ordinary C memory semantics and does not model memory-mapped device transactions.

[Execution checks](../crates/uda-analysis/src/c/branches/tests.rs) compile both forms with Clang at O0 and O2 under UBSan. They compare return values, ordered call traces and final memory over 65,536 inputs per example. Additional tests cover alternate incoming jumps, changes to the base, intervening stores, volatile loads, hidden declarations and competing loop exits.

## Return values, non-returning guards and loop exits

The [exit pass](../crates/uda-analysis/src/render/outcomes.rs) checks the lifted graph before changing the rendered result. For x86-64 SysV and Win64 leaves it suppresses a spurious final return of an untouched RAX when the function stores through an argument register and no alternate result, opaque effect, call or warning intervenes. It leaves ARM64 alone because an unchanged X0 can be an input returned directly. This is a conservative heuristic for common calling conventions. An unobserved private convention can still disagree.

A terminal call can remove a trailing else or invert a return guard only when its address matches an instruction marked non-returning. C export requires a never-returning prototype and compatible uses before declaring an external call non-returning. A self-call in a void function remains a statement. The [pair exporter](../crates/uda-analysis/src/c/results.rs) parses guarded, read-only return expressions and packs each half at the inferred width. This requires prior evidence of a pair. In the [executable fixture](../benchmarks/loop28/exits.c), removing the caller that reads both halves makes the high half ambiguous and UDA recovers only the scalar low result.

The [loop pass](../crates/uda-analysis/src/c/latches.rs) moves up to three disjoint backedge copies to the next iteration's entry. It seeds their sources before the first iteration and requires an independent write before each source is read in the body. On the final iteration the exit test skips the copies, preserving the last values read after the loop. Cyclic transfers, mixed widths, escaping addresses, nested control flow and local declarations prevent the rewrite. An executable test compares results and a running trace for 65,536 inputs at two optimization levels with undefined-behavior checks.

See the [paired measurements](../benchmarks/loop28/README.md) and the [new holdout](../benchmarks/eighth/README.md).
