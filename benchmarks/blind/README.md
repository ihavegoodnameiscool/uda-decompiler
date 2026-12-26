# Independent local comparison · 14 December 2026

UDA scored **164/360 (45.6%)** against **173/360 (48.1%)** for local Hex-Rays 9.4.0.260713. Both hit 143 cases, UDA alone hit 21, IDA alone hit 30 and neither hit 166. The difference was −2.5 percentage points. A descriptive 95% bootstrap interval for UDA minus IDA was −6.7 to +1.7 points (10,000 draws, clustering repeated builds by project and function name, seed 20261214). This measures sampling sensitivity within three projects. It cannot quantify generalization to other projects.

[Function results](results.csv) · [Frozen selection and binary hashes](manifest.json)

A hit follows the public sample rule of perfect on **any** DecBench metric. A correct graph shape alone suffices even with incorrect expressions or types. This is a local holdout using the DecBench scorer. The public sample was used for development and its scores should be kept separate.

| Build | Cases | UDA | IDA with addresses | IDA automatic |
|---|---:|---:|---:|---:|
| [cJSON 1.7.18](https://github.com/DaveGamble/cJSON/releases/tag/v1.7.18) O0 |60|37|39|39|
| cJSON O2 |60|21|17|9|
| [Lua 5.4.7](https://www.lua.org/ftp/) O0 |60|31|37|37|
| Lua O2 |60|24|22|22|
| [LZ4 1.10.0](https://github.com/lz4/lz4/releases/tag/v1.10.0) O0 |60|32|40|40|
| LZ4 O2 |60|19|18|10|
| O0 |180|100|116|116|
| O2 |180|64|57|41|
| Total |360|164|173|157|

| Diagnostic | UDA | IDA with addresses |
|---|---:|---:|
| Returned code |359|359|
| Perfect graph among scored |160/359|168/358|
| Perfect type score among scored |15/322|18/322|
| Perfect assembly similarity among scored |9/359|17/359|
| Compiled after scorer fixups |359/359|226/359|
| Median exported lines among outputs |52|19|
| Hit with at least two branching source nodes |18/155|34/155|
| Perfect graph with at least two branching source nodes |16/155|33/155|

With only mutually available metrics per case the totals are 163 vs 172. On 357 shared graphs UDA has lower edit distance in 69, IDA in 112, with 176 ties. On 358 shared assembly scores mean similarity is 0.241 vs 0.348, including compiler failures as zero. The assembly metric can award full credit without byte identity. Recompiling helper-heavy UDA C is easier than compiling IDA pseudocode. No generated code was executed or checked for equivalent behavior. Line counts include declarations and helpers, so they describe output size only.

## Procedure and limitations

The frozen UDA executable SHA-256 was `4c1e46c4c543e5c5a50b13bc3812ca9830edcd373c66c01ace83ed87b01fabaf`. No UDA changes were made. The three projects were absent from the prior public sample manifest. This excludes known sample overlap, with no guarantee about historical exposure to public sources. Treat these cases as seen from now on.

GCC 12.2 compiled six non-PIE x86-64 Linux ELFs. Each stripped text section was checked against its debug reference. Before running either decompiler, select_cases.py selected the first 60 names per build sorted by SHA-256 of project:name among unique, positive-size text function symbols with C identifiers and a unique source graph, excluding main. The parser rejected Lua lvm.c because of computed gotos, excluding that translation unit from both builds. There were 255 distinct project/name pairs. Different optimizations can retain different functions. Results cover C only, with no ARM64 or C++ tests.

Both tools received stripped inputs. UDA used decompile ADDRESS --c. IDA first used automatic analysis with exact entry checks. At 39 missed entries a second fresh database requested add_func at the supplied start without a length or name. Only those 39 rows were retried and 38 recovered. This makes the address-supplied comparison the closest to UDA's interface. Automatic scores use the original outputs alone. Missing outputs count as misses. UDA could not export LZ4HC_getCLevelParams at O0, IDA missed cJSON_ReplaceItemViaPointer at O2 and the scorer lacked an IDA graph for Lua error_expected at O2.

Only the evaluator used source graphs, DWARF and reference names. It remapped each emitted function's own name after export per external ingestion and removed trailing UDA warning text. Both tools used the same text-only type correspondence fallback. That differs from native IDA line provenance. Inputs and exports remain local under target/blind-v1.

## Reproduction on this Mac

Use the [pinned DecBench environment](../decbench/README.md) at /tmp/uda-db-env and the existing target/decbench-v2/tools compiler bridge. Start the local compiler container with Colima running, then work from a fresh target subdirectory containing the frozen uda and archives below. Verify hashes before extraction. The scripts assume the local IDA Professional 9.4 installation.

| Archive | SHA-256 |
|---|---|
| [lua.tgz](https://www.lua.org/ftp/lua-5.4.7.tar.gz) | 9fbf5e28ef86c69858f6d3d34eccc32e911c1a28b4120ff3e84aaa70cfbf1e30 |
| [json.tgz](https://codeload.github.com/DaveGamble/cJSON/tar.gz/refs/tags/v1.7.18) | 3aa806844a03442c00769b83e99970be70fbef03735ff898f4811dd03b9f5ee5 |
| [lz.tgz](https://codeload.github.com/lz4/lz4/tar.gz/refs/tags/v1.10.0) | 537512904744b35e232912055ccf8ec66d768639ff3abe5788d90d792ec5f48b |

```sh
docker run -d --rm --name uda-db-gcc --network none --read-only --tmpfs /tmp:rw,noexec,nosuid,size=768m --user 65534:65534 --cap-drop ALL uda-decbench-gcc sleep infinity
B=../../benchmarks/blind
P=/tmp/uda-db-env/bin/python
bash "$B/build.sh"
"$P" "$B/select_cases.py"
cmp manifest.json "$B/manifest.json"
"$P" "$B/run.py"
"$P" "$B/assist.py"
bash "$B/score.sh"
"$P" "$B/report.py"
docker stop -t 1 uda-db-gcc
```
