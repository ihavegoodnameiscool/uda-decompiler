# DecBench sample set, 14 December 2026

UDA scored **91/250 (36.4%)** on the public sample set.
The previous UDA build scored 76/250. The published IDA reference
scored 77/250. A function counts once when any metric is perfect.
This is an in-sample result. Development used the public failures, and these
figures establish neither general superiority nor semantic equivalence.

[Evaluation procedure](README.md) · [Summary](verified-sample-set.json) · [Paired cases](paired-sample-set.json)

## Coverage and exact matches

| Metric | Previous UDA | UDA | IDA | UDA vs IDA on shared rows |
|---|---:|---:|---:|---:|
| Graph | 68/246 | 80/246 | 68/239 | 78 vs 68 of 239 |
| Types | 13/234 | 17/234 | 15/230 | 15 vs 15 of 228 |
| Bytes | 2/250 | 2/250 | 4/154 | 0 vs 4 of 154 |

Counting only metrics available for all three builds on each function, UDA
moved from 73 to **88 of 243**. IDA scored 77.
The two exact UDA byte matches fell outside IDA's byte coverage. On the
shared byte rows IDA still leads.

## Original 17 cases

UDA recovered 14 of 17 cases on at least one common metric.
An exact graph and an exact type result are different achievements.

| Function | IDA exact | UDA exact | UDA graph distance, before → after |
|---|---|---|---:|
| `fill_inbuf` | types | — | 61 → 2 |
| `sendAccel` | types | — | 3 → 3 |
| `user_name` | graph | graph | 5 → 0 |
| `usart_set_baudrate` | graph and types | graph | 4 → 0 |
| `read_files` | graph | graph | 5 → 0 |
| `print_problem` | graph | graph | 5 → 0 |
| `i2cWait` | graph | graph | 15 → 0 |
| `validate_trigname` | graph | — | 45 → 8 |
| `console_getc` | types | types | 18 → 18 |
| `perror_fatal` | graph and types | graph | 132 → 0 |
| `rl_message` | graph | graph | 10 → 0 |
| `PartialCRC` | types | types | 3 → 3 |
| `print_line_tail` | graph | graph | 25 → 0 |
| `bsOpenReadStream` | graph | graph | 28 → 0 |
| `IRC_Connect` | graph | graph | 9 → 0 |
| `close_files` | types | types | 28 → 28 |
| `xmemcmpi` | graph and types | graph and types | 5 → 0 |

The remaining graph differences include shared failure paths in
`fill_inbuf` and early termination in `validate_trigname`. The Thumb
lifting pass recovers conversions and arithmetic in `sendAccel`, but
counter and result recovery remain incomplete. The exact graph score for
`usart_set_baudrate` coincided with a type regression from 0.67 to 0.33.
UDA now infers a pointer for the integer used as a peripheral address.

## Regression checks

No previously perfect metric was lost. Lower graph distance is better.
Higher type and byte similarities are better.

| Metric | Improved | Regressed | Mean before | Mean after |
|---|---:|---:|---:|---:|
| Graph | 20 | 4 | 36.4187 | 34.3130 |
| Types | 4 | 1 | 0.1805 | 0.1926 |
| Bytes | 35 | 6 | 0.1638 | 0.1695 |

All 250 raw exports passed host Clang syntax checking. DecBench compiled all
250 after its fixup pass. UDA emitted no warnings for 68 functions.
The export was repeated with identical CLI records. The separate fixture
checks cover 16 C builds, a stripped x86-64 ELF and eight Thumb VFP register
effects. No DecBench input or generated output was executed.

The local scorer used the published IDA results. No new IDA run or submission
was performed. The decompiler receives the binary and function address only.
Symbolic reference names and reference scores enter the comparison after
extraction. The compiled C still uses external machine-state helpers and
the variable scorer uses its legacy correspondence fallback.
