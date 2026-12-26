# Independent comparison on physics, serialization and media libraries

[Selection and hashes](manifest.json) · [Per-case scores](results.csv) · [Audit log](summary.txt) · [Other evaluations](../second/README.md)

## Blind results

**IDA won the overall comparison by 16 matches.** UDA scored 248/905 (27.40%) and IDA scored 264/905 (29.17%). UDA matched 22 cases that IDA missed. IDA matched 38 that UDA missed. The previous UDA build scored 243. All five new matches came from three distinct functions. No previous exact matches were lost.

| Subset | Cases | Prior UDA | UDA | IDA | UDA minus IDA |
|---|---:|---:|---:|---:|---:|
| Box2D | 432 | 139 | 139 | 159 | −20 |
| MPack | 404 | 91 | 92 | 93 | −1 |
| libogg | 69 | 13 | 17 | 12 | +5 |
| ARM64 | 453 | 124 | 129 | 135 | −6 |
| x86-64 | 452 | 119 | 119 | 129 | −10 |
| Zero branching nodes | 252 | 174 | 174 | 173 | +1 |
| One branching node | 127 | 14 | 14 | 32 | −18 |
| Two or more branching nodes | 526 | 55 | 60 | 59 | +1 |

The project, architecture and branch rows are separate breakdowns of the same 905 cases. The two C projects together gave UDA 109 matches against 105 for IDA. The only C++ project accounted for the overall deficit. One-branch cases were the largest gap by source graph shape. Of the 38 IDA-only matches, 29 already contained no goto in UDA. The largest recurring misses were the Box2D functions GetInverse22 and Solve22, four builds each.

Among the 854 cases with a graph for both tools, UDA had the lower graph distance on 187 and IDA on 266. UDA had 245 exact matches on that subset and IDA had 264. Missing and unparsed graphs cost UDA three cases and IDA 48 in the full-sample calculation. IDA needed a supplied start for 95 cases. There were no timeouts. The descriptive 95% cluster bootstrap interval for the full-sample difference was −4.34 to +0.67 percentage points. This does not establish a general winner on future projects.

UDA reduced gotos from 687 to 542, and lines exceeding 120 characters from 1,747 to 338. Its median export was 51 lines compared with IDA’s 30. Clang accepted 898 UDA exports compared with 901 for the baseline. The three new syntax failures and four pre-existing problems involved inferred records. The original results above remain frozen.

### Design

This sample was reserved after the miniz, Expat and double-conversion results became available. That earlier sample then informed development. The new projects were absent from the prior local benchmark lists. Exposure outside this repository is unknown. The build matrix and case addresses were fixed before scoring either tool. No compiler source, reference symbol names or IDA results were supplied to UDA.

| Library | Domain | Cases |
|---|---|---:|
| [Box2D 2.4.1](https://github.com/erincatto/box2d/tree/v2.4.1) | C++ physics engine | 432 |
| [MPack 1.1.1](https://github.com/ludocode/mpack/tree/v1.1.1) | C MessagePack reader and writer | 404 |
| [libogg 1.3.5](https://github.com/xiph/ogg/tree/v1.3.5) | C media container framing | 69 |

There are 905 function/build pairs across 220 distinct project/name groups. The projects contribute different numbers of eligible functions. The score weights each pair equally. These are stripped Linux library builds, covering AArch64 and x86-64, GCC 12 and Clang 14, at O0, O2 and Os. This sample does not represent every language, platform or compiler, and omits ambiguous source matches.

See the [protocol and reproduction instructions](../second/README.md#reproduction). Use S=third, the [pinned archives](sources.sha256) and the same licensed IDA Professional 9.4 installation. The first evaluation used a fresh local IDA database per build with address assistance. Missing outputs and graphs count as misses. Exact matches compare control flow using DecBench's graph metric. They do not establish executable equivalence, signature accuracy or overall product superiority. Syntax checks use Clang in GNU C11 mode on UDA exports, suppress warnings and skip linking. No benchmark program or decompiled library code was executed.

| Artifact | SHA-256 |
|---|---|
| Baseline UDA | `5480ec395a30bb76712776e46237596b25973f8e15e89909fe6dfbf2633f9d60` |
| Candidate UDA | `8544af8aacbc7cc6cc74f34466d0443691a7be5ce9c1411b5ecdfef2c62a81e8` |
| Selection | `bba8b5cacc0ced0b49b384571fe4ff5e2e7fbfd96e3164c4624897d497dc2994` |

### Where the remaining errors appear

The [paired listing counts](listing-metrics.txt) cover 902 cases with text from both UDA builds. The number of exports containing calls with placeholder arguments dropped from 538 to 421. Explicit temporary variables used for simultaneous assignments dropped from 1,118 to 481. These are descriptive text counts from [listing_metrics.py](../second/listing_metrics.py).

Of 38 cases matched only by IDA, 23 Box2D listings retained at least one opaque instruction. Sixteen of those 23 had a single branching point in the source. The eleven repeated misses in GetInverse22, GetSymInverse33 and Solve22 all contained unsupported floating-point instructions. On ARM64 these include comparisons and conditional selects. On x86-64 they include scalar SSE operations. These observations identify targets for future development. They do not prove that lifting those operations will restore all eleven graphs.

### Post-evaluation correction

After the blind evaluation, I fixed C lowering for inferred arrays of records. The writer uses the recovered stride for element addresses and field width for loads and stores. It rejects conflicting layouts. The [full replay](recheck.csv) changed seven listings. [All 905 exports passed syntax checks](recheck-summary.txt), up from 898. Every exact match outcome stayed the same. The C-only correction used UDA SHA-256 `f2a4aebb58f8731ca4042585f7ad7461bca38bf9843ac41fa503c0120af5dba4`. The development tables remain measurements of the preceding binary. This replay is a regression check.

### Release verification

The final CLI executable matches the post-evaluation hash. The desktop release built successfully. The locked workspace release test run passed 445 tests with no failures. Two pre-existing desktop memory stress tests remained ignored. The generated C rewrite tests compare return values and observable call order on 11 controlled examples, each over 65,536 inputs at O0 and O2. A separate [controlled source comparison](../fresh/execute.py) passed 16/16 listings for both UDA and IDA across the two architectures. Those checks exercise small arithmetic programs. The independent library scores measure graph similarity only.
