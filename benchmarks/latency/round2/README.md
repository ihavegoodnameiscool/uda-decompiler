# Second latency pass

[Graph](latency.png) · [Original methodology](../README.md) · [Timing driver](../../../crates/uda-analysis/examples/latency.rs)

The two fresh runs use the same local ARM64 RobloxPlayer image and deterministic order as the [previous](../final.csv) [runs](../final2.csv). Each row below uses the mean time per address over two runs. The main sample measures Session::decompile after loading the image. The initial cold request is included. The desktop check below measures startup separately.

| Metric | Original | Previous | Current |
|---|---:|---:|---:|
| Median | 167.9 ms | 23.3 ms | 16.1 ms |
| Late median | 180.8 ms | 30.1 ms | 16.6 ms |
| 95th percentile | 2016.9 ms | 336.6 ms | 179.4 ms |
| Maximum | 3967.7 ms | 576.5 ms | 339.7 ms |
| Total | 35.11 s | 5.70 s | 3.19 s |

89 of 90 addresses improved from the previous build. One went from 9.4 to 13.0 ms. Pseudocode and warning digests matched at all 90 addresses. A single Ledger control run changed from 1.95 to 1.94 seconds across 90 functions with matching output digests. The improvement depends on the workload.

The backend avoids local candidate scans when whole-image evidence is required. When following calls on large ARM64 binaries it can collect dispatch summaries without deriving unrelated object layouts. The selected function still gets full layout inference. Provisional data-flow states skip construction of unused argument contexts. The desktop handles pending requests between name batches and delivers the result through a separate bounded channel.

Run `python3 benchmarks/latency/round2/plot.py` with Matplotlib to check the pairs and rebuild the graph. The optimized timing executable had SHA-256 `b66da8721d14b883c0485944d5be1ae87bfeeb319e59da45e8bd33facd1625f8`.

## Startup and inference checks

The desktop worker test queues the request immediately after worker start and polls at roughly 16 ms intervals. It includes session setup, scheduling and result delivery. File parsing and actual painting are outside the timer. The comparison starts after the first callback optimization and before changing the desktop scheduler. Three trials for the same late address took 624, 640 and 615 ms before, then 449, 436 and 451 ms with the final build. The median dropped from 624 to 449 ms. All earlier trials delivered after 435,703 names. The final build delivered after 86,016 to 90,112 names.

The workspace suite passed 487 tests with four ignored. Two of those were then run explicitly against this image. The inference test compared ordinary and specialized dispatch summaries across 97 pages and verified that layout requests upgrade the cache. All matched.

```sh
export UDA_TIMING_IMAGE=/Applications/Roblox.app/Contents/MacOS/RobloxPlayer
export UDA_TIMING_ADDRESS=10484622c
cargo test --release --locked -p uda-desktop first_request_during_discovery -- --ignored --nocapture
cargo test --release --locked -p uda-analysis --lib dispatch_pages_match_full_inference -- --ignored --nocapture
```
