# Expanded holdout protocol · 14 December 2026

## Selection

New upstream sources, absent from the previous project lists, are [LibYAML 0.2.5](https://github.com/yaml/libyaml/tree/0.2.5), [LibTomMath 1.3.0](https://github.com/libtom/libtommath/tree/v1.3.0), [TinyXML-2 10.0.0](https://github.com/leethomason/tinyxml2/tree/10.0.0), and [pugixml 1.14](https://github.com/zeux/pugixml/tree/v1.14). These are public libraries. Historical exposure outside our known evaluations is unknown. Treat them as development data after this run.

The matrix uses Linux x86-64 and AArch64 ELF, GCC 12 and Clang 14, and O0, O1, O2, O3 and Os. LibTomMath used a unity build. Its two Clang O0 builds would not link because of unresolved platform-specific random providers. The other 78 builds contributed 36 cases each. There are **2,808 function/build pairs across 439 distinct project/function names**. Source functions recur across targets, so do not treat the 2,808 as independent observations.

The [selection script](select_matrix.py) matches nonzero text symbols with unique unqualified names and addresses against nondegenerate source graphs. For C++ it uses Tree-sitter to extract unambiguous ordinary function bodies, omitting unsupported definitions such as constructors. Each body gets a dummy signature solely for source graph extraction because the whole-file parser rejects constructor initializers. This limits the C++ sample, especially overloads, and cannot evaluate signature accuracy. The graph parser can further reduce eligibility. The sample takes the first 36 eligible names per build ordered by SHA-256 of build name, colon and function name. The [manifest](manifest.json) was locked before running the tools. Each stripped input has the same text section as its reference.

## Execution and scoring

Only stripped binaries and start addresses went to the tools. Local IDA Professional 9.4 with Hex-Rays runs automatic analysis and attempts to create missing entries at supplied addresses after processing automatic entries. Both UDA builds use the native C export with a 45 second per-function timeout. No benchmark binaries or generated code are executed. Input archives and decompiled listings are kept out of the repository.

The primary measure is a perfect DecBench graph score (graph edit distance zero). This compares control-flow shape, including entry and exit roles. It does not verify expressions, types, readability, or runtime behavior. The scorer parses each output separately, looks up the graph for the declared function rather than any extern prototypes, and uses the pinned DecBench GED implementation. Missing exports, timeouts, failed decompilations and missing graphs are misses. Paired diagnostics further restrict to graphs available for both tools. Line counts include declarations, exclude trailing UDA warning sections, and cover only returned text. C++ source signatures are synthetic, and the compiler matrix includes targets outside the previous recompilation toolchain. The main comparison therefore uses graph scores alone.

The [earlier 360 cases](../blind/README.md) are a separate development regression set. The new export was rescored using the original graph, type and assembly metrics, retaining the frozen local IDA outputs and scores. The original any-perfect rule counts a case once if at least one metric is perfect. The two datasets have different endpoints and should never be pooled.

## Reproduction

Use the Mac environment and pinned packages in [the previous instructions](../blind/README.md), plus tree-sitter-cpp 0.23.4. A local Docker compiler image can be built with the supplied Dockerfile using the existing uda-decbench-gcc base. The original compiler container was provisioned with the same apt packages. Run in a fresh target subdirectory with the new binary named uda, the old binary in ../blind-v1/uda and Colima running.

```sh
B=../../benchmarks/holdout
P=/tmp/uda-db-env/bin/python
docker build -t uda-matrix:local "$B"
bash "$B/prepare.sh"
"$P" "$B/run.py" ida
"$P" "$B/run.py" old
"$P" "$B/run.py" uda
"$P" "$B/score_matrix.py"
```

Use only locally generated graph caches. For the 360-case rerun use recheck.sh in a separate empty target subdirectory with ../holdout/uda, the prior blind-v1 artifacts and the original compiler bridge container active. Rebuilding binaries from modified working trees can change results. Compare the frozen hashes below.

| Artifact | SHA-256 |
|---|---|
| Previous UDA | 4c1e46c4c543e5c5a50b13bc3812ca9830edcd373c66c01ace83ed87b01fabaf |
| New UDA | 75d74f1cdbdb701e21de7c02d2f9a2fddb6a9476f58d967d62894a409884e32b |
| Sample manifest | 210c9d2ba35a8588d97ed2385c948871962b213a3693c264eaf525bd6f50a802 |
