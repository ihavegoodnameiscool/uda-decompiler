# Independent control-flow evaluation

[Results and interpretation](report.md) · [Sample and hashes](manifest.json) · [Independent cases](independent.csv) · [Expanded cases](expanded.csv)

### Design

The sample was selected before scoring, using [bzip2 1.0.8](https://sourceware.org/pub/bzip2/), [zlib 1.3.1](https://github.com/madler/zlib/tree/v1.3.1) and [JsonCpp 1.9.6](https://github.com/open-source-parsers/jsoncpp/tree/1.9.6). These projects were held out from this development pass. Historical exposure elsewhere is unknown. This is a local comparison using DecBench's graph metric. The projects become development data after this run.

The [expanded protocol](../holdout/METHOD.md) applies with 36 builds of these three libraries across Linux AArch64 and x86-64, GCC 12 and Clang 14, at O0, O2 and Os. The compiler inputs are pinned in [sources.sha256](sources.sha256). No library binary or library decompilation is executed. Available source graphs, eligible symbols and the hash ordering determine the sample of up to 36 per build. This yields 1,019 cases from 144 distinct project/name pairs. Parser limitations and symbol availability affect coverage, especially for C++ and optimized binaries. Repeated builds of the same function are correlated. Dummy signatures are used for extracting unambiguous C++ function bodies.

A perfect match means zero graph edit distance with the source, including entry and exit roles. All missing or unparsed outputs count as misses. The graph metric cannot check data flow, concrete values, signatures or readability. Clang checks for UDA accept GNU C11 with warnings suppressed and no linking. Long lines over 120 characters and goto counts are descriptive only. IDA and UDA use different type spellings and formatting. The interval resamples project/name groups with replacement 10,000 times with seed 20261214. It covers sampling variation within these projects only.

### Reproduction

Use the [existing environment](../holdout/METHOD.md) and local IDA 9.4. The baseline binary must be at target/flow-ready/uda. The expanded replay also requires the earlier target/flow-ready data and score caches. Use only trusted, locally generated graph caches. Use a separate empty directory under target for each run. The first comparison used the frozen pre-shift binary listed in the report.

For the fresh sample, from that empty directory, copy the candidate binary as uda and run the following commands.

```sh
set -e
P=/tmp/uda-db-env/bin/python
B=../../benchmarks
bash "$B/fresh/prepare.sh"
cmp manifest.json "$B/fresh/manifest.json"
"$P" "$B/holdout/run.py" ida
"$P" "$B/holdout/run.py" old --flow
"$P" "$B/holdout/run.py" uda
"$P" "$B/holdout/score_matrix.py"
"$P" "$B/holdout/check_exports.py"
"$P" "$B/fresh/verify.py"
```

For the expanded run, from another empty directory, the replay copies target/release/uda.

```sh
set -e
P=/tmp/uda-db-env/bin/python
B=../../benchmarks
"$P" "$B/holdout/replay.py" --flow
"$P" "$B/holdout/check_exports.py"
"$P" "$B/fresh/verify.py"
```

The follow-up x86 replay runs from a new empty directory with the previous artifact directory passed to replay_x64.py. It decompiles every x86 case and reuses ARM64 results. It reuses graph scores for byte-identical build outputs and syntax results for identical text.

### Execution checks

In another clean directory under target, place the UDA executable as uda and run fixtures.py using the same Python environment. This builds only [eight original arithmetic and control-flow functions](fixtures.c) using GCC O2 on both architectures. Inspect the generated listings before executing execute.py. It compares every integer input from 0 to 65,535 against the source using native Clang O0 and O2 with signed wraparound, and maps IDA's calling convention and integer type spellings to native C. Missing conditions count as unresolved. These are small bounded fixtures with no external data, memory accesses through arguments or system calls. They are a separate smoke test. None of these outcomes contribute to the graph scores.
