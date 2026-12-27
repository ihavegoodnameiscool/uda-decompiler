# UDA detailed reference

[First walkthrough](start.md) · [Desktop](#desktop) · [Assistant](#opencode-go-assistant) · [Shortcuts](#desktop-workspace) · [CLI](#cli) · [Decompilation](#decompile-and-follow-calls) · [Library](#library) · [Checks](#checks)

This is the full desktop, assistant, CLI, library, and development reference. [Back to the overview](../README.md).

## Desktop

```sh
cargo run --release --locked -p uda-desktop
cargo run --release --locked -p uda-desktop -- /path/to/program
```

Without a path, UDA inspects its own executable. Use the folder button or
drop a trusted program onto the window. The input stays read-only.

The strip below the toolbar maps the file from left to right. Blue and
ochre spans show file-backed code and data sections. Grey includes headers,
gaps and bytes outside the mapped sections. The white marker follows the
selection. Hover for details or click a section to jump to its start.

The **Functions** list fills in as a background worker examines the entry
point, named functions, Mach-O function starts and reachable call targets.
Use **All symbols** to browse the original names. The bottom pane shows
how many functions have been checked, references found and functions left
incomplete. The total can increase as UDA discovers more functions.

Press **Shift+F12** to filter Strings. Click a result or press Enter for
the first match. **Disassembly** shows the declaration in context, with
a generated label, section, address and reference count. A and W mark
printable ASCII and its UTF-16LE representation. UDA scans file-backed
data sections for runs of at least four characters. Some may be non-text
data. A trailing zero is shown only when present in the file.

Press **X** on a string or click **References** to open the
[cross-reference chooser](desktop-references.png). Select a reference
with the mouse or arrow keys. Press **F5** to decompile the containing
function, **Enter** to visit the instruction or **Esc** to cancel. Results
update while indexing. An empty list can mean UDA missed a reference. Follow a
linked call in pseudocode to read the callee, or right-click for the
instruction address. **Alt Left** retraces your steps.

In pseudocode, click an orange string argument to visit the exact data
address. Clicking the function name follows the callee. Literal recovery
works on demand while the background index is still running.

[Strings and references](desktop-strings.png) · [Pseudocode](desktop-pseudocode.png) · [Inline string example](desktop-literals.png)

**Data?**, **Call?** and **Tail?** mark inferred references. The index is
static and can miss references, especially through indirect calls. The
desktop can queue up to 2 million distinct functions per file. It checks
the other limits between functions (100 million instruction visits, 10 million
reference candidates or 12 million block ranges). The displayed reference
count excludes duplicates. The status and Output pane identify the limit
that stopped indexing. The incomplete count tracks functions with warnings
or failed analysis, independently of how many remain in the queue.
You can still request pseudocode after indexing stops. Reopening the file
rebuilds the in-memory index.

### OpenCode Go assistant

Click the chat icon beside the command palette or press **Cmd/Ctrl Shift A**
to open the [assistant](desktop-chat.png). Paste an
[OpenCode Go](https://opencode.ai/docs/console/go/) API key in **Settings** (gear icon),
choose a model and click **Done**. UDA keeps the key in memory for the
session. Alternatively set `OPENCODE_GO_API_KEY` before launch. The fallback
is `OPENCODE_API_KEY`. Set `UDA_GO_MODEL` to override `deepseek-v4.1-flash`.
Use a tool-capable chat model ID from the [Go catalog](https://opencode.ai/inference/go/v1/models).

The [chat start screen](desktop-quick-actions.png) shows the current
location and up to three incoming references. Click a source name to visit
the referring instruction or choose a quick action to draft a question.
Switch between **Chat** and **Investigate** without losing the draft.
Expand an action row to inspect the tool calls. The copy icon on each
answer copies the original text including code fences. The clipboard icon
inside a code block copies just that snippet. Click the model name to open
settings or the shield marked **Ask** to change tool permissions.

Right-click an instruction, data row or pseudocode line to prepare a question.
**Insert selected text** copies a bounded excerpt into the draft. Review
it and press **Cmd/Ctrl Enter** to send. Try “Open a new tab, follow the
selected string to a caller, and explain how that function uses it.”
Click the address on your question to return to its original location
and view. Click an address below an answer to inspect the evidence.
While reading earlier messages, use the down arrow in the header to
scroll to the latest reply.

#### Find addresses and resume a search

Type `/find Current identity is %d` in chat and send it to run a local
search without an API request. Try a function name, symbol, alias, partial
literal or mapped hex address. UDA ranks up to 12 matches and shows up to
four references per match. Each reference lists the instruction address
followed by the containing function. Click a mapped address to visit it.
These are static virtual addresses. Results can change as indexing finishes.
Local searches stay outside the assistant’s conversation memory.

Regular chat can request the same search with **lookup_address**. Expand
an action to see its arguments and a result excerpt. During a run, the
panel shows the active tool, latest result and any plan the assistant
has provided. After three consecutive duplicate reads, regular chat
requests a final summary with tools disabled to interrupt a loop.
**Continue** drafts a follow-up using the saved progress. **Get update**
drafts a summary request with tools disabled. Send the draft to proceed.

#### Improve a function

Press **F5** and choose **Improve function** in the pseudocode toolbar or
context menu. **Request improvements** sends a separate request to OpenCode
Go with up to 100 pseudocode lines, recovered input evidence, call sites,
warnings and up to three caller names and addresses. This request has no
tools or chat history.

In the [review panel](desktop-improve.png), check the source lines
and click an evidence address to inspect the instructions. Toggle each
proposed function name, local name or parameter declaration to recompute
the before and after views. UDA previews the function and up to three
related functions. A parameter passed unchanged to a direct callee can
have a separate, unchecked proposal. Selecting it checks the declaration
against the callee's own evidence.

UDA checks field offsets and widths, requires observed equality or
inequality comparisons for enum values, and accepts nested pointer types
only when supported by the recovered dereferences. Verify the meaning of
names, signedness and enum labels yourself. **Apply selected** saves the
batch in the binary's notebook. The active listing refreshes and other
affected listings are rebuilt when opened. **Project → Undo last edit**
reverts the batch in one step. These changes leave the binary untouched.

#### Live chat and inline explanations

Right-click a pseudocode line and choose **Explain this line**, or highlight
an expression and choose **Ask assistant about selection**. Review the draft
and press **Cmd/Ctrl Enter**. The [inline explanation](desktop-inline.png)
is attached to the highlighted lines. Dismiss it in the listing or read the
full answer in chat. Notebook edits hide explanations from older revisions.

Chat displays text as it arrives from a streaming provider, including
headings, lists, emphasis, simple pipe tables and code blocks. Click a
mapped hexadecimal address in a reply to jump to it. Teal markers identify
functions under inspection. Follow-up actions depend on the current view.
Investigations and improvement proposals wait for complete structured
responses before displaying their results.

#### Investigations

Open **Cmd/Ctrl Shift A**, choose **Investigate**, ask a question and
click **Start**. For example, “How does this function calculate the total?
Trace its callers, check the field widths, and tell me what is uncertain.”
The **Investigate** button on the program map also prepares a question.

The [live checklist](desktop-investigation.png) tracks two to five
checks and a separate review. Click completed checks to see their
provisional findings. A question mark indicates an unresolved check.
The assistant can search the index, follow call paths and compare functions.
It reads pseudocode in the background. You can keep browsing while it works.
Tools that omit an address use the starting location.

Investigation tools have read-only access to the open binary. They cannot
edit the notebook, change tabs or read attached files. Approve each action
or choose **Ask → Auto-approve for this file** before starting. This
permission also applies to regular chat. A run can use multiple paid Go
requests. Checks and final review have no fixed tool call count.

UDA adds numbered addresses from successful inspections to the report.
Search matches alone cannot support a conclusion. A report with supported
conclusions requires at least one new inspection cited during review.
If an earlier finding changes, the report retains the earlier assessment.
These checks establish where evidence came from. Verify the interpretation
against the cited code.

**Pause** or close the panel to suspend the run. **Resume** continues in
the same session. A failed Go request pauses for **Retry**. **Cancel**
discards queued actions and keeps completed checks as unreviewed text.
Already submitted work may finish. Clearing chat, opening another file or
quitting UDA discards the investigation.

#### Regular chat

**Map program flow** prepares a question about the entry point. For a
focused investigation, try “Compare this function with its two main callees.
Check the arguments and SSA. Cite the branches that support your answer.
Save the unresolved questions as a plan.” The assistant can use the
following sources of evidence.

| Area | What UDA provides |
| --- | --- |
| Function | Basic blocks and successors, lifted instructions, SSA when available, recovered types, call arguments and memory references |
| Relationships | Three-level caller or callee graphs with up to 96 nodes, shortest paths up to six levels within 256 nodes, context-specific decompilation |
| Binary | Paginated function and reference indexes, symbol and string search, raw file pages including unmapped bytes |
| Comparison | One to four functions per request, two at a time on background threads |
| Workspace | Tabs, history, bookmarks, panels, listings, pseudocode, comments and aliases |

The indexes can be incomplete while discovery runs or if an analysis budget
is reached. Inferred calls and missing edges need manual verification.
A plan describes intended work. Check the action log and cited locations
for what the assistant actually inspected.

#### Reconstruct a parameter

Open a function with **F5**, press **Cmd/Ctrl Shift A** and select
**Project → Edit recovered parameters**. This editor and the program map
work locally without an API key. Choose a register input, edit its name
and type or the proposed field names, then click **Preview change**.
Compare the [before and after lines](desktop-reconstruction.png) and
expand **Instruction evidence** to check offsets and widths.

For an assistant proposal, try “Decompile this function, inspect its
input_evidence and callers, then use review_input to propose a name and
structure for one input. Explain what remains uncertain.”
Even with automatic tool approval, you decide whether to **Apply to
pseudocode** or **Reject**. Applying refreshes the listing and saves the
choice with the binary. **Original pseudocode** shows the baseline.
**Undo last edit** keeps up to 12 changes in the current session.

UDA checks fixed-width scalar types and direct constant-offset field
accesses through 64-bit pointers against SSA. Names and signedness still
require judgment. Direct callers can show argument labels, and compatible
callers that pass an input through unchanged can inherit its declaration.
Ambiguous or indirect calls do not establish a forwarding relationship.
These edits affect pseudocode presentation only.

#### Explore the program

Open **Map** in the assistant to see the [program map](desktop-program-map.png).
Select a topic or a connection between topics, search for a string or
try “Where is configuration parsed?” Select a function to inspect its
callers, calls and data. **Find related functions** ranks shared targets.
Search for `@1060D4B05` to find references to that hexadecimal address.
**Investigate** prepares a question for review before sending.

Topic hints come from names, strings and relationships. Verify them in
the listing, especially in stripped binaries. **Opened** and **Unexplored**
track which functions you have viewed in pseudocode. **Partial** flags
graph warnings, unresolved calls or warnings from the last viewed
decompilation. The map retains up to 64 outgoing links per function.
Use the cross-reference view for the full indexed list.
UDA caches the map and visit history under `~/.uda/maps` by binary SHA-256.

#### Project and permissions

**Project** opens a searchable notebook. UDA stores approved notes, plans,
display aliases, comments and proposed type layouts in
`~/.uda/projects/<binary-sha256>.json`. The same bytes reopen the same
notebook. **Resume** prepares a follow-up question. Only a user can confirm
a finding. Unconfirm a protected name or type before replacing it. Removing
an alias restores the original display. Local names match entire tokens
in one function. Free-form type and structure notes remain separate from
the reviewed parameter edits described above.

Use **Attach text** for up to eight UTF-8 files of at most 2 MB each.
Attachment names go with the next question. UDA asks before sending each
excerpt. **Export report** creates a new Markdown file containing the binary
digest, notebook entries, current plan and assistant answers. Review the
file before sharing it. The model cannot select arbitrary paths, execute
shell commands, control processes or modify the input binary.

Sending shares your question, a bounded history of up to 16 prior turns
(including starting addresses, answers and excerpts from tool results),
the current address, highlighted name, line numbers and view metadata with
OpenCode Go. Tool results can include source excerpts, notes, pseudocode,
assembly, symbols, strings, references and raw bytes. Only use files you
can share. Go requests use a per-conversation session ID and UDA's own
user agent as described in the [Go client guide](https://opencode.ai/docs/console/go/#where-can-i-use-it).

By default UDA asks before each tool action and sharing its result.
**Auto-approve for this file** permits automatic analysis,
including reading the notebook and binary. Saving annotations, closing
tabs and reading attached text still require review. Chat and Investigate have no fixed tool call cap. Long runs can
use multiple paid requests. Provider and context limits still apply. Older tool exchanges
can be dropped to fit context. A separate in-memory record keeps the
original questions and selected observations through follow-ups. It
does not retain raw attachment reads. Answers may quote attached text.
This history resets when you clear chat, change files or quit. In regular chat, **Stop** and closing the panel discard
pending responses. Already submitted requests may still count against
your plan. **Clear** (broom icon) and opening a file reset chat, attachments and
automatic permission. Saved notebook entries remain. **Forget key** clears
the in-app key without changing the launching environment.

### Desktop workspace

Use **Cmd/Ctrl Shift P** or the command icon beside the address field to
open the [command palette](desktop-commands.png). Filter by name and
press Enter to run a command. Click a shortcut to reassign it. The palette
also includes **Restore default shortcuts** and **Reset panel layout**.

Click either panel icon at the far right of the toolbar to hide or show it.
Drag the navigator icon left or right, or the inspector icon to the top or
bottom. Drop in the middle to [float a panel](desktop-panels.png)
inside the window. Right-click either icon for the same choices. Drag a
divider or a floating panel corner to resize. UDA saves the layout and key
bindings in `~/.uda/workspace.json` on normal exit.

Use **+** to open a [second tab](desktop-tabs.png) at the current
location. Tabs share the binary and keep separate history, scroll positions
and selections. Tabs last for the current session. Hover over a function
link to preview cached pseudocode or instructions. Click a variable to
highlight matching names. Tab follows the selected call between views when
an instruction address is available. Other statements can only be mapped
to the current function or location.

Click a section in the file map to jump to its start. Drag along the map
and release to visit a location. The thin line below tracks indexing.
Interactive decompilation runs on a separate worker and checks for
superseded requests between analysis stages. After 250 ms of inactivity
it may prepare one direct callee. The per-file cache holds up to 96
results with an estimated 16 MiB budget. UDA refreshes provisional results
when indexing finishes.

**Output** shows load results and navigation errors. **Selection** shows
instruction or byte details. **File information** includes the SHA-256 digest.
Right-click an instruction to copy its address, bytes or text, add a bookmark
or jump to the matching hex position.

| Action | Control |
| --- | --- |
| Open a binary | Cmd/Ctrl O |
| Open Strings | Shift F12 |
| Filter the active sidebar tab | Cmd/Ctrl F |
| Go to a hexadecimal virtual address | Cmd/Ctrl G, then Enter |
| Show references to and from the selection | X |
| Toggle assembly and pseudocode | Tab or F5 |
| Duplicate or close a tab | Cmd/Ctrl T or Cmd/Ctrl W, middle-click to close |
| Next or previous tab | Ctrl Tab or Ctrl Shift Tab |
| Highlight text in pseudocode, disassembly, data or hex | Drag across the text |
| Copy the selection, or the full pseudocode when nothing is selected | Cmd/Ctrl C |
| Select the whole function or disassembly page | Cmd/Ctrl A |
| Clear selection, then go back when clear | Esc |
| Move between instructions or data rows | Up or Down |
| Toggle a session bookmark | Cmd/Ctrl B or double-click an unlinked instruction |
| Revisit a navigation step | Alt Left or Alt Right, mouse back or forward |

The disassembly tab shows up to 512 linear instructions per page.
The double chevron continues at the next instruction. **Hex view** shows
file-backed bytes in the current section. Switch between the listing and
Hex view at the same address. Bookmarks last until the file is replaced
or the app closes.

See the [desktop design review](desktop-design.md) for layout goals and checks.

## CLI

With a recent stable Rust toolchain, run these from the workspace root on macOS or Linux.

```sh
cargo build --locked -p uda
cargo run --locked -p uda -- target/debug/uda
cargo run --locked -p uda -- target/debug/uda symbols main
cargo run --locked -p uda -- target/debug/uda disasm --count 8
cargo run --locked -p uda -- target/debug/uda --json disasm --count 8
```

On Windows use target/debug/uda.exe as the input path. Replace the input with
your own linked executable or shared library. Pass `disasm --address 0x...`
with a preferred virtual address from the listing. Decimal addresses work too.
The JSON output represents addresses as unsigned integers. Use a lossless
integer parser for values above the exact range of JavaScript numbers.

## Decompile and follow calls

UDA has a native Rust static analysis engine in `uda-analysis`. Its first
interface is the CLI. Try it on the [Rust example](../crates/uda-analysis/examples/ledger.rs)
from the workspace root on macOS or Linux.

```sh
cargo build --locked --release -p uda
rustc --edition 2024 -C opt-level=2 crates/uda-analysis/examples/ledger.rs -o target/ledger
target/release/uda target/ledger functions ledger
target/release/uda target/ledger trace total --to adjust --arguments
target/release/uda target/ledger trace adjust --callers --to total
target/release/uda target/ledger decompile invoice --blocks
target/release/uda target/ledger decompile total --ssa
target/release/uda target/ledger decompile total --typed
target/release/uda target/ledger decompile total --c
target/release/uda target/ledger --json decompile total
target/release/uda target/ledger diagnostics
target/release/uda target/ledger --json diagnostics --decompile
```

The desktop **Output** tab lists the reasons for incomplete graphs when
indexing finishes. Each row shows affected functions, occurrences and up to
three example addresses. The CLI `diagnostics` command checks the initial
function candidates. Add `--decompile` to see why individual groups fell
back to register output, which instructions remain opaque and how often
the argument list is incomplete.

**Partial SSA** keeps structured code around uncertain calls and explicit
stack accesses. A trailing `...` marks missing argument information.
A hint such as `x1? = 17` shows likely register setup based on multiple
callers or the instructions immediately before an indirect callback.
Use `trace --arguments` for register widths and decisions that apply only
at a particular call. See the [examples](quality/calls-example.txt)
and [signature measurements](quality.md#recovering-call-arguments). See the [shared format call](quality/partial-messages.txt)
and [signature examples](quality/partial-signatures.txt).

UDA can show two integer results from a single ARM64 or System V x86-64
call, and an ARM64 return buffer as a separate `out` operand. When the
stack layout is clear, it can show locals across branches and indexed
reads from a fixed buffer. See [examples](quality/results-example.txt)
and [coverage and limits](quality.md#return-values-and-stack-locals).

On macOS, UDA can follow selected library calls through Mach-O stubs to
typed declarations. It also recognises guarded ARM64 jump tables, including
signed relative offsets, and marks calls that cannot return normally.
The backend lifts selected integer SIMD operations, ordered memory accesses
and conditional comparisons. See the [instruction and switch examples](quality/instructions-example.txt),
[trace with parameter types](quality/flow-trace.txt) and
[coverage measurements](quality.md#instruction-coverage-and-control-flow).

The example calls `invoice` inside a loop. Its two calls to `adjust` have
different addresses. Use `--code` for pseudocode, `--arguments` to include
reaching writes, or `--dot` to export the call graph. `--to` keeps every
shortest path within the trace bounds. Function selectors accept names,
unique final name components and virtual addresses. Omitting the selector
starts at the program entry point.

For ARM64 Mach-O virtual calls, start a trace where the object or callback
is known. Use `--to` with a C++ method name to separate different receivers
of the same call. The desktop lists inferred destinations as `Call?` and
`Tail?`. See the [worked example](quality/dispatch-example.txt) and
[scope of the analysis](decompiler.md#indirect-calls-and-virtual-dispatch).

UDA can follow an ARM64 object from a stack constructor or a heap factory
into a virtual call. A trace may show a concrete method even when the
generic function has several possible receivers. Inferred fields use hex
byte offsets, so `this->field_10` starts at byte 16. Use `decompile --json`
to inspect each field's width and read or write evidence. See the
[compiled example and checks](quality.md#objects-and-cross-function-types).

These are **possible static paths**. UDA does not run the input. Indirect
destinations can be unknown, signatures are inferred and some operations
remain in assembly. See [design, evidence and limits](decompiler.md).

Use `--ssa` to inspect individual definitions and the values merged at each
control-flow join. `bits32` denotes an observed 32-bit value with uncertain
signedness. `ptr<bits32>` denotes a pointer used for 32-bit memory accesses.
Names such as `arg1` and `counter` are inferred. The JSON field `rendering`
identifies the pass that produced the text. See the [quality benchmark](quality.md)
for supported cases, local IDA comparison and reproducible checks.

## Library

```rust
let bytes = std::fs::read(path)?;
let image = uda_core::Image::parse(&bytes)?;
let listing = image.disassemble(image.info().entry, 16)?;
let session = uda_analysis::Session::new(&image)?;
let entry = session.resolve(None)?;
let report = session.decompile(entry)?;
let trace = session.trace(entry, 3, 64, false)?;
```

The image borrows the input. Section and symbol names are displayed as lossy
UTF-8. Symbol lookup uses available definition tables and can be empty for
stripped programs. The CLI reads the entire file and never launches the input.
Use trusted builds during development. Parsing runs in process.

The loader uses the Rust object crate for ELF, PE and thin Mach-O images.
Instruction listings use iced-x86 for x86 and x86-64 and yaxpeax-arm for
little-endian AArch64, ARM and Thumb. No external disassembler is required.
The 32-bit lifters are experimental. ARM mode selection uses ELF mapping
symbols, M-profile attributes and the entry state. Mixed-mode transfers,
floating-point instructions and stack arguments have limited coverage.
Native C export can recover i386 stack parameters in fixed EBP frames.
It keeps uncertain accesses explicit. On x86-64 ELF, the Rust gimli reader
recovers function ranges from linker unwind records in stripped binaries.
See the [DecBench evaluation](../benchmarks/decbench/README.md) for details.
A listing reads linearly within one file-backed text section, up to 4096
instructions. It can continue past a return or encounter embedded data.
The stop reason distinguishes a count limit, section end and invalid or
incomplete instruction. Only resume at next_address after a count limit.
The analysis engine also reads Mach-O function starts and some linked
pointer slots. It does not apply general relocations or load shared libraries.

## Compare pseudocode

Open the offline [ARM64](quality/aarch64-apple-darwin-expressions.html) or
[x86-64](quality/x86_64-linux-android-expressions.html) report in a browser.
Pick a function and optimisation level, then choose IDA or the previous UDA
build. The Rust or C++ source appears below the listings. Try `nested_fold` at
O2 to compare local declarations, then `split_return` to inspect early
returns. The quality tests require clang++ for the C++ fixtures.
See [reproduction and limits](quality.md#expressions-locals-and-types).

## Checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run --locked -p uda-analysis --example quality
```

### Native scalar C export

Use `decompile NAME --typed` for parameter annotations in the recovered
listing. Use `decompile NAME --c` for GNU C11 output. The exporter builds
expression trees from the structured listing. It models register addresses
as integer byte offsets, with typed pointers at the function boundary.
External declarations represent missing routines, machine state and
unresolved effects. Warnings are retained as comments. Unsupported constructs
can still prevent export. Treat this text as an analysis aid. Compiling it
does not establish equivalent behaviour or make it safe to run.

See the [DecBench procedure and results](../benchmarks/decbench/README.md).
