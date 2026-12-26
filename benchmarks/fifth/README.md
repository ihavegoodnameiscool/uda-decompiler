# Blind floating-point comparison on Raymath and SpeexDSP

[Selection and hashes](manifest.json) · [Blind scores](blind.csv) · [Audit](blind-summary.txt) · [Instruction counts](blind-coverage.txt) · [Subsequent replay](replay.csv)

On the first blind run, UDA produced **498 exact control-flow graph matches out of 864** and IDA 9.4 produced **510**. The earlier UDA build scored 508. UDA alone matched 47 cases and IDA alone matched 59. Among 829 cases with graphs from both, UDA had lower graph distance on 112 and IDA on 198. Missing graphs count as misses. The approximate 95% interval for the UDA minus IDA difference spans −4.39 to +1.67 percentage points when resampling by project and function name.

| Subset | Cases | Previous UDA | Blind UDA | IDA |
|---|---:|---:|---:|---:|
| Raymath | 432 | 345 | 337 | 325 |
| SpeexDSP | 432 | 163 | 161 | 185 |
| ARM64 | 432 | 251 | 244 | 241 |
| x86-64 | 432 | 257 | 254 | 269 |
| O0 | 288 | 202 | 201 | 214 |
| O2 | 288 | 142 | 139 | 130 |
| Os | 288 | 164 | 158 | 166 |

Explicit assembly fallbacks went from 19,944 to 170 across the paired listings. Of 42 cases where only IDA matched the graph and the old UDA export contained an assembly fallback, 32 lost every fallback and zero became exact matches. The graph metric ignores most arithmetic. Modeling floating-point edge cases can introduce extra branches.

The first run produced 860 exports accepted by Clang. Both builds had two missing local declarations in SpeexDSP. Two additional Raymath exports had a collision between register and temporary names. Keep the blind scores separate from [subsequent development](../fourth/README.md).

## Selection

These were new projects for this evaluation series. The sample contains 219 distinct project and function names across 24 stripped Linux ELF builds. It uses the raymath header from raylib 5.5 and seven SpeexDSP 1.2.1 source files configured for floating point. See the [build](build.sh), [archive hashes](sources.sha256) and [preparation script](prepare.sh). Builds use GCC 12 and Clang 14 on ARM64 and x86-64 at O0, O2 and Os. Selection takes 36 eligible functions per build ordered by a deterministic hash. The manifest was frozen before scoring. Prior exposure outside the project is unknown. Neither the selected library programs nor their decompiled exports were run.

The procedure follows the [matrix method](../holdout/METHOD.md) with the new source list and optimization levels. IDA received function addresses and could request creation of missing functions. UDA received stripped binaries and function addresses. No type or source annotations were passed to either tool.

The first blind UDA SHA-256 was `2e530b1d1db9ce4d80b2e56374ca8fbecedac513eac3610f8fb456f309bcf801`. The manifest SHA-256 was `055ca819e9d8d599b66a927f24076291c57156a740cbfcb62c1d4bc9ef80537b`.

## Replay after development

[Replay scores](replay.csv) · [Audit](replay-summary.txt) · [Fallback and regression counts](replay-coverage.txt)

The subsequent build recovered the two missing Raymath declarations. It passed 862 syntax checks, the same number as the pre-work baseline. Explicit assembly fallbacks fell further to 111 in 44 listings. UDA matched 496 graphs, down two from the first run. IDA remained at 510. The two additional losses came from representing more instructions in C. The remaining syntax failures were present before this work. This sample is now development data.
