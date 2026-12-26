# Independent check on SDS and libcsv

The [frozen manifest](manifest.json) contains 706 cases from 72 distinct project/function pairs. Neither project had been used for the previous seven matrices. The inputs were selected before testing either decompiler. IDA Professional 9.4 ran locally on the same stripped builds and entry addresses. The harness requested creation of missing functions for 139 addresses after autoanalysis. See the [IDA driver](../holdout/ida.py).

| First comparison | Cases | Prior UDA | Candidate | IDA |
|---|---:|---:|---:|---:|
| All | 706 | 231 | 231 | 287 |
| Both graphs | 698 | 231 | 231 | 287 |
| Multiple source branches, both graphs | 295 | 41 | 41 | 62 |
| SDS | 432 | 139 | 139 | 157 |
| libcsv | 274 | 92 | 92 | 130 |

The first run favored IDA by 7.93 percentage points. A 10,000-sample bootstrap grouped by project and function name gives an approximate 95% interval of −13.43 to −2.60 percentage points for UDA minus IDA. The sample covers two C libraries. Individual builds of a function are correlated. The scorer compares graphs, and cannot establish functional equivalence.

The [first candidate](blind.csv) and [replay after correcting development regressions](replay.csv) had the same number of matches. The new libraries were unseen only for the first run. The replay reused the frozen IDA results. Both UDA versions lacked a C export for x86-64 GCC Os sdsavail. The other 705 exports passed syntax checks. IDA had seven missing or unparsed graphs.

## Reproduction

The [preparation script](prepare.sh) fetches commit-pinned [SDS](https://github.com/antirez/sds/tree/5347739b1581fcba74fd5cab1fc21d2aef317d71) and [libcsv](https://github.com/rgamble/libcsv/tree/b1d5212831842ee5869d99bc208a21837e4037d5), checks archive hashes and uses the local uda-matrix compiler image. The [selector](../holdout/select_matrix.py) chooses up to 36 eligible functions per build by hash. GCC and Clang each compile both projects for ARM64 and x86-64 at O0, O2 and Os.

From a clean subdirectory of target, run `bash ../../benchmarks/seventh/prepare.sh`. With the two executables named baseline and uda, the local DecBench environment and IDA installed, run `bash ../../benchmarks/seventh/run.sh`. From the repository root, `python3 benchmarks/seventh/report.py` audits the stored first-run rows and `python3 benchmarks/cf/compare.py` verifies baseline and IDA rows across runs.

| Artifact | SHA-256 |
|---|---|
| Manifest | `ab36110b0a0783e8c72161fd299cfa00153a186e46adc9f2aefe66ec6b30006d` |
| Baseline | `8550c43f130d6071037090e3cba97546cbe15cb17ee68a5bd55770c503058c3e` |
| First candidate | `46284697dbd75894fe07b63e8cfa0c84a31ad83de1ae9ddf78d7c6763f5e60fb` |
| Replay | `1468e5a0ed11c41e6f2e4bc88636727605ef7d1faf9216ecac65f533e16d0469` |
