# Interactive decompilation latency

[Timing driver](../../crates/uda-analysis/examples/latency.rs) · [Chart](latency.png) · [Paired measurements](plot.py)

The release driver uses the desktop backend's Session::decompile on a loaded ARM64 image. Each run starts a fresh session. The clock includes the first request and lazy index creation. It excludes file loading, function discovery, background indexing and queue delays, conversion to desktop lines and drawing. This measures a backend component of F5 latency. It cannot predict the full delay during active indexing.

The local RobloxPlayer image contained 435,703 non-import function entries. Sorted by address, the 30 entries per region span approximately 8–24%, 42–58% and 75–91% of this list. The driver rotates the starting region each round. These positions compare identical functions across builds. Complexity varies by region, so this does not establish that address alone causes a delay.

| Per-function measurement | Before | After |
|---|---:|---:|
| Median | 167.9 ms | 23.3 ms |
| 95th percentile | 2,016.9 ms | 336.6 ms |
| Maximum | 3,967.7 ms | 576.5 ms |
| Sum over 90 requests | 35.11 s | 5.70 s |

The chart and table average two measurements for each address before computing percentiles. All 90 functions ran faster. Pseudocode and warning digests matched across all four runs. A separate single pair of runs on the smaller Ledger file also matched at all 90 addresses. Its total changed from 1.96 to 1.95 seconds. Digest comparisons check for output regressions on this sample and cannot establish semantic correctness.

The earlier implementation rebuilt primary C++ method ownership from every class on each object index page. The new code shares immutable ownership per session, keeps ambiguous entries ambiguous, and merges locally observed layouts in method order. Register state borrows names from the graph. Terminal blocks still contribute observations after the data-flow pass converges.

## Reproduction

Build the same driver for each revision with the same toolchain. Run twice with the same file for each build, saving the standard output as base.csv and base2.csv for the original and final.csv and final2.csv for the optimized build. For the Ledger check use ledger.csv and ledger2.csv. The report script uses Matplotlib.

```sh
cargo build --release --locked -p uda-analysis --example latency
target/release/examples/latency /path/to/binary 30
python3 benchmarks/latency/plot.py
```

| File | SHA-256 |
|---|---|
| Input | `8f4de8a135a1e41beb5ad748d6770864e04e459093370b49e24820d28882cc21` |
| Original timing driver | `97b1f69292b66979e6241ce13ff2f4bfebb67c1c1e1fd2a030dd2059b0e06a53` |
| Optimized timing driver | `ed05e9336ba19a4993182e254b3f3e982d12d0a3d31b558b00464be2a44cf988` |
