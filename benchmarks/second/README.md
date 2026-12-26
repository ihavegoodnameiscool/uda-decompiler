# Cross-project evaluation · 14 December 2026

[First blind run](blind.csv) · [First audit](blind-summary.txt) · [Recheck after development](replay.csv) · [New independent run](../third/README.md)

## First blind result

IDA led by 51 exact control-flow graph matches on the 1,210 newly selected cases. UDA scored 162 (13.39%) and IDA scored 213 (17.60%). The previous UDA build scored 158. UDA alone matched 14, IDA alone matched 65. Among 1,182 cases with both graphs available, UDA had lower graph distance on 257 and IDA on 618. A cluster bootstrap interval for UDA minus IDA was −6.81 to −2.03 percentage points.

| Source project | Cases | Prior UDA | Blind UDA | IDA 9.4 |
|---|---:|---:|---:|---:|
| [miniz 3.0.2](https://github.com/richgel999/miniz/tree/3.0.2) | 346 | 62 | 63 | 94 |
| [Expat 2.6.4](https://github.com/libexpat/libexpat/tree/R_2_6_4) | 432 | 65 | 66 | 81 |
| [double-conversion 3.3.0](https://github.com/google/double-conversion/tree/v3.3.0) | 432 | 31 | 33 | 38 |

The first blind run used a binary built before two existing regression tests exposed a mixed return-type error. I preserved that run and its scores. The corrected inference keeps uncertain results when a path skips a void call, with a narrow exception for conditional deallocation. Later work used this sample for development, including the three export failures and common cases involving file offsets and short-circuit guards. The later replay is reported separately. The [next sample](../third/manifest.json) stayed outside that work.

## Development replays

The [expanded](expanded.csv), [earlier independent](previous.csv) and [miniz, Expat and double-conversion](replay.csv) replays used UDA SHA-256 `8544af8aacbc7cc6cc74f34466d0443691a7be5ce9c1411b5ecdfef2c62a81e8`. That same build entered the new [905-case blind evaluation](../third/README.md). The three development replays reused the original IDA listings. Each case received a fresh UDA export. Cached graph scores were reused only for unchanged listing files.

| Evaluation | Cases | Prior UDA | UDA | IDA | Clang syntax accepted | UDA gotos, before → after |
|---|---:|---:|---:|---:|---:|---:|
| [Expanded](expanded-summary.txt) | 2,808 | 703 | 710 | 682 | 2,808 | 11,522 → 9,974 |
| [bzip2, zlib, JsonCpp](previous-summary.txt) | 1,019 | 319 | 335 | 352 | 1,019 | 1,357 → 1,352 |
| [miniz, Expat, double-conversion](replay-summary.txt) | 1,210 | 158 | 175 | 213 | 1,210 | 13,010 → 3,540 |

There were zero lost exact matches against the prior UDA build on each of these three sets. All 20 earlier bzip2, zlib and JsonCpp export failures were resolved, including nine missing listings. Lines longer than 120 characters fell from 6,645 to 624 on that set. The three-project replay after the first blind run changed 55 rows and added 13 exact matches over the initial 162. Its remaining deficit was 38 matches. Much of the reduction in goto counts came from double-conversion, where prior UDA listings could extend thousands of lines beyond a call.

The expanded result is a development lead of 28 matches with a descriptive 95% cluster interval of −0.47 to +2.66 percentage points. Among 2,705 cases with graphs for both tools, UDA matched 701 versus 682 for IDA. IDA was closer on 1,012 and UDA on 569. A higher exact match count can coexist with substantially larger errors on the remaining functions.

Run `python3 benchmarks/second/compare.py` to check the published rows. The [paired listing counts for the earlier set](previous-listings.txt) and [second set](replay-listings.txt) cover cases with text on both sides. In particular, 308 of the earlier 1,010 paired listings still use argument placeholders, down from 443.

## Protocol

Both new samples follow the [expanded protocol](../holdout/METHOD.md) with GCC 12 and Clang 14 on stripped non-PIE Linux x86-64 and AArch64 at O0, O2 and Os. Each uses 36 builds. Input archives have [pinned checksums](sources.sha256). The [selection](manifest.json) includes 351 distinct project/name pairs. For each build, SHA-256 ordering selects at most 36 eligible names before either tool is scored. Inputs go to the tools with start addresses only. IDA Professional 9.4 with Hex-Rays runs automatic analysis and attempts to add missing starts. UDA runs the Rust CLI with C export. No third-party programs or their decompiled listings are executed.

A match means zero DecBench graph edit distance to the source, including entry and exit roles. Missing outputs, timeouts and unparsed graphs count as misses. Clang syntax checks run separately on UDA exports in GNU C11 mode with warnings suppressed. Syntax success permits unresolved externals and says nothing about linking. Perfect graph matches can still have incorrect calculations or types. C++ coverage is restricted by symbol and source ambiguity. Dummy declarations wrap selected C++ bodies for source graph extraction. The experiment omits automatic function discovery and does not measure the UI.

Repeated builds of one function are correlated. The interval resamples project/name groups 10,000 times using seed 20261214. It describes variation within the sample. Historical exposure to these public sources outside this project is unknown. Repeated development and new evaluations must be considered when interpreting a win.

## Reproduction

The [environment and pinned dependencies](../holdout/METHOD.md) include a local licensed IDA install, the uda-matrix Docker compiler image and the local DecBench virtual environment. Use a separate empty directory immediately under target for each run. Supply the frozen baseline executable as baseline. The first sample needs the original candidate executable to reproduce the first blind scores. The current executable produces the development replay.

```sh
set -e
P=/tmp/uda-db-env/bin/python
B=../../benchmarks
S=second
bash "$B/$S/prepare.sh"
cmp manifest.json "$B/$S/manifest.json"
"$P" "$B/holdout/run.py" old --baseline
"$P" "$B/holdout/run.py" ida
"$P" "$B/second/replay.py" ../release/uda
"$P" "$B/second/diagnose.py" verified.csv
```

Set S to third to reproduce the next sample. The [recheck script](recheck.py) accepts the UDA executable and an existing local comparison directory. It regenerates every UDA listing, reuses scores for identical listing files, and reruns syntax checks. Only use your own trusted local graph caches. The [audit](../fresh/verify.py) checks input hashes, addresses and coverage, and checks frozen UDA and IDA records for the two historical datasets.

| Frozen artifact | SHA-256 |
|---|---|
| UDA baseline | `5480ec395a30bb76712776e46237596b25973f8e15e89909fe6dfbf2633f9d60` |
| First blind UDA | `75916791a7124d155a8a6d3923073747fc22945d6ced981f9c59a18f3985117f` |
| First blind manifest | `d6228f7e1418415ef271f807ca98eb36b3ef32be54a57e15ae4add4ad614bc71` |

## Implementation and checks

- AArch64 ELF import recovery verifies the PLT instruction sequence and relocation slot. Known library contracts supply fixed arguments, results and non-returning calls. ELF symbol spellings retain leading underscores. The literal input format pass admits known scan routines only with immutable format data and matching register writes. It leaves uncertain argument lists open.
- The shared renderer converts eligible local edges into loops, exits, continues and guards. It checks scope and incoming references. The C writer also recognizes counted loops, short-circuit returns and shared failure conditions. It keeps calls on their original conditional paths.
- C export removes some redundant word casts and unnecessary parallel copy temporaries. It retains cyclic copies and respects operand widths. Long expressions wrap outside literals. Export formatting accounts for much of the reduction in long lines.
- The C writer handles unprototyped callback parameters, address subtraction from stack buffers, compound indexed accesses, and a mixed-width pair result. It can still emit opaque operations, partial argument markers and stand-in declarations.

The benchmark runs the CLI C export. Native pseudocode shares the import and local control-flow changes, while the C-only formatting and rewrites can differ. No benchmark symbol names, source graphs or IDA listings participate in a decompilation.

### Worked example from development data

On an AArch64 conversion wrapper, UDA previously emitted an unresolved call with the format and destination relegated to a comment. The final call uses the imported symbol and the destination argument.

```c
if (__isoc99_sscanf(arg1, "%lf", arg2) == 1) return 1; /* 0x401f24 */
return 0;
```

This is the TinyXML-2 Clang O1 case at address 0x401f10. Return status and argument recovery are separate from reconstructing exact high-level types. The generated prototype for this variadic import still lacks the source-level destination pointer type.
