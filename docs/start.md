# Your first decompilation

[Overview](../README.md) · [Shortcut reference](reference.md#desktop-workspace) · [CLI](reference.md#cli)

Start with a question you can check against the source. **Does `invoice` apply the same adjustment twice?** The [Ledger example](../crates/uda-analysis/examples/ledger.rs) has five named functions, a loop and an indirect call. You can do this exercise locally without an assistant or a separate decompiler.

## Build the example

After [installing Rust and cloning the repository](../README.md#run-uda), run these commands from the directory containing `Cargo.toml`. The examples use macOS or Linux shell syntax.

```sh
cargo build --release --locked -p uda -p uda-desktop
rustc --edition 2024 -C opt-level=2 crates/uda-analysis/examples/ledger.rs -o target/ledger
target/release/uda-desktop target/ledger
```

The last command opens the compiled example for inspection. Leave that terminal open. Use a second terminal in the same directory for the CLI steps.

## Follow the calls

1. In **Functions**, search for `ledger::invoice`. Select it and press **F5**. The function list grows while UDA builds the index.
2. Find the two calls to `adjust`. Compare their first arguments. The second call adds 10 to the amount, while both calls pass the same discount.
3. Click `adjust` to follow the call. Find the comparison against 100. Press **Tab** to see which instructions implement it. A compiler can select between values without a branch.
4. Use **Alt + Left** to return. With the function entry selected, press **X** to inspect references. Look for the call from `total`. Choose it and press **F5** to see the loop.

[See the reference chooser](desktop-references.png) · [See a pseudocode listing](desktop-pseudocode.png)

## Check the result in a terminal

```sh
target/release/uda target/ledger functions ledger
target/release/uda target/ledger trace total --to adjust --arguments
target/release/uda target/ledger decompile invoice --blocks
```

The trace should lead from `total` through `invoice` to `adjust`. Here is the pseudocode from one optimized Apple Silicon build. Addresses and inferred types can vary with your compiler and target.

```c
bits32 ledger::invoice(i32 arg1, bits32 arg2) {
    bits32 result = ledger::adjust(arg1, arg2); /* 0x1000009e0 */
    return ledger::adjust((arg1 + 10), arg2) + result; /* 0x1000009f0 */
}
```

The two addresses in the comments are **call sites**. Both instructions call the same function. The code preserves the two inputs and the addition, but the compiler left no requirement to keep the names `amount` and `discount`. Here `bits32` records a known width without claiming signedness.

For a concrete check, try `invoice(95, 7)` on paper. The first adjustment adds 2 to 95. The second subtracts 7 from 105. Their sum is **195**. Compare with the [original Rust function](../crates/uda-analysis/examples/ledger.rs#L13-L18).

## If you get stuck

| Symptom | What to try |
| --- | --- |
| Cargo cannot find the manifest | Run the commands from the repository root, alongside `Cargo.lock`. |
| The window shows UDA itself | You started without an input. Press **Cmd/Ctrl + O** and open `target/ledger`. |
| A shortcut types into a filter | Click the listing first. On a Mac try **Fn + F5**. |
| A string opens as data | Select the declaration, press **X**, choose an instruction that uses it, then press **F5**. |
| A function name is missing | Check **All symbols** and the indexing status. For stripped files, use an address from the listing with **Cmd/Ctrl + G**. |
| A listing contains warnings or assembly | Open **Output** for diagnostics. Compare with **Tab** or use `--blocks`. Some instructions and indirect calls remain unresolved. |
| The assistant asks for a key | Close Settings and use `/find invoice` for a local lookup. Read the [sharing rules](reference.md#project-and-permissions) before sending code to a provider. |

For a deeper look, [inspect the intermediate representation](reference.md#decompile-and-follow-calls), [review a proposed parameter](reference.md#reconstruct-a-parameter) or [check the archived measurements](../benchmarks/README.md#check-the-numbers).
