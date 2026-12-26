# First run on libschrift and utf8proc

The 718 cases were selected and the manifest frozen before testing the changes. The first candidate is the same binary used on the eight earlier matrices. Neither project appeared in those matrices. The cases share source code across builds, so 718 is a build-level count.

[Preparation](prepare.sh) checks the archive hashes for [libschrift](https://github.com/tomolt/libschrift/tree/20820ee2fa2f1cec2b1c60d87f149909e47b2e33) and [utf8proc](https://github.com/JuliaStrings/utf8proc/tree/f72a4023617e2d879f2ca93086fd02bc7e3149fe). The [build](build.sh) uses the existing uda-matrix image. The [selector](../holdout/select_matrix.py) chooses up to 36 functions by hash per build across ARM64 and x86-64, GCC and Clang, O0, O2 and Os.

From a clean subdirectory of target, run `bash ../../benchmarks/eighth/prepare.sh`. Place the prior and new executables there as baseline and uda. With the local DecBench environment and IDA available, run `bash ../../benchmarks/eighth/run.sh`. The script checks the manifest before decompiling. From the repository root, `python3 benchmarks/eighth/report.py` checks the archived [first-run rows](blind.csv) against the manifest and rebuilds [summary.csv](summary.csv).

| Artifact | SHA-256 |
|---|---|
| Manifest | `522aefdd2b811b8ab087b6122e76bc438cc94764f5fe82029b47622f0827c228` |
| Baseline | `1468e5a0ed11c41e6f2e4bc88636727605ef7d1faf9216ecac65f533e16d0469` |
| Candidate | `08e280e45cb8d7fa32b39df6e2c9531a1ade7d4213e7a41b782c941ecc7cecd9` |
