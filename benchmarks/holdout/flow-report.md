# Control flow and C export replay · 14 December 2026

[Per-case results](flow-results.csv) · [Summary](flow-summary.txt) · [Original results](README.md) · [Method](METHOD.md)

This is a development replay. We examined failures from the earlier evaluation, then regenerated UDA output on all 2,808 cases (439 distinct project/function names) across the same 78 stripped inputs. The original addresses, reference graphs, scoring function and local Hex-Rays outputs stayed fixed. Repeated builds of a function are correlated. These numbers measure graph shape on this corpus. They cannot establish general parity or semantic equivalence.

| Exact graph matches | Cases | Previous UDA | Revised UDA | IDA |
|---|---:|---:|---:|---:|
| Overall | 2,808 | 545 | 634 | 682 |
| ARM64 | 1,404 | 250 | 302 | 338 |
| x86-64 | 1,404 | 295 | 332 | 344 |
| C | 1,368 | 205 | 235 | 278 |
| C++ | 1,440 | 340 | 399 | 404 |
| GCC | 1,440 | 305 | 350 | 398 |
| Clang | 1,368 | 240 | 284 | 284 |
| O0 | 504 | 145 | 210 | 254 |
| O1 | 576 | 102 | 112 | 114 |
| O2 | 576 | 91 | 94 | 93 |
| O3 | 576 | 75 | 76 | 77 |
| Os | 576 | 132 | 142 | 144 |
| No branching source nodes | 754 | 417 | 427 | 423 |
| One | 471 | 110 | 150 | 144 |
| Two or more | 1,583 | 18 | 57 | 115 |

The net gap fell by 89 cases, from 137 to 48 (65.0% closed). Gains span 51 project/function names, with no previously perfect matches lost. Of the 89 new matches, 14 came from previously missing exports and 75 came from previously scorable cases. Of the latter set of 2,632 paired graphs, 268 distances improved and 74 worsened. Exact matches and changes in edit distance measure different things.

### Export coverage

All 162 previously unsupported ARM64 exports and all 14 missing x86-64 exports now pass Clang syntax checking. The 162 ARM64 cases yielded 10 exact graph matches against IDA’s 11. Across the full corpus, syntax passes rose from 1,902 to 2,808. That includes 730 earlier outputs that the graph parser accepted even though Clang rejected them, plus the 176 missing outputs.

### What changed

- The C writer now handles tentative callback arguments, indirect targets, output arguments, and multiline indirect jumps. It keeps uncertainty visible with comments and external helpers. A non-returning jump helper preserves the destination and register-state expressions. It does not identify the destination's behavior.
- Named stack storage, typed indexed loads, split-register return packing, entry-state declarations and explicit missing arguments address C representation failures. The native listing retains indexed reads for word-sized loads.
- The exit pass moves small terminal continuations into nested branches and replaces exits from single-iteration scopes with returns, preserving nested loop transfers. It also combines identical entry and latch tests and simplifies selected conditional assignments. Conservative guards reject external entries, shadowing, unsupported transfers and large expansions.
- All 401 release analysis tests passed. Controlled differential tests compare returns and effect traces over 65,536 inputs per synthetic fixture at O0 and O2. No code from external benchmark programs is run. Clang syntax checks use GNU C11 with warnings suppressed. Syntactically accepted code can still require external definitions and contain incorrect inferred types or behavior.

### Remaining limitations

IDA still leads on cases with multiple branch nodes by 58. That is larger than the net gap because UDA leads in the simpler groups. The O0 gap overlaps with the complexity gap. Across the 2,705 cases with graphs from both tools, UDA scored 625 exact matches and IDA scored 682. The original scorer excluded 75 IDA listings it could not parse, and 28 IDA cases had no output. The [prior syntax sensitivity check](README.md) recovered three more IDA hits when register annotations were removed.

Median UDA output grew from 50 to 54 lines across returned listings. The coverage changed and some rewrites duplicate short epilogues. Readability and runtime equivalence require separate validation.

### Reproduction

The frozen baseline lives under target/holdout. Use a new empty sibling directory under target. The replay checks stripped binary digests and imports only the earlier reference, baseline and IDA artifacts. Use trusted local graph caches only.

```sh
B=../../benchmarks/holdout
P=/tmp/uda-db-env/bin/python
"$P" "$B/replay.py" > log
"$P" "$B/check_exports.py" > syntax.log
"$P" "$B/validate_replay.py"
```

The result columns old, uda and ida refer to the previous UDA build, this replay, and the saved local IDA 9.4 run. The [manifest](manifest.json) is unchanged. The revised UDA binary SHA-256 is `28b1319140d30ede25c1782ad3beac2c971ed2e7f5bc1c64b3ff8a2b21f26904`.
