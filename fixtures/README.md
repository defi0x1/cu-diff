# CU diff fixtures

Run each case on a fresh VM state with signature verification disabled. Keys in these scenarios are deterministic test addresses. The cases use no network and require no private keys.

## Controlled regression

[regress](regress/src/lib.rs) is an MIT-licensed test program. Compare `regress_v1.so` to `regress_v2.so` using [regress.json](../examples/regress.json). Both builds invoke the same Memo binary with the four bytes `done`. They set their own return data **after** CPI because an invocation can overwrite it.

| Function | Expected change in v2 on the long case |
| --- | --- |
| `checksum` | Scans 256 bytes twice and halves the sum. More VM instructions, same value. |
| `log_input` | Logs 256 bytes instead of 16. Higher syscall charge even if its own instruction count falls. |
| `notify` | Same CPI and same child cost. Count child CU once across the whole call tree. |
| `unchanged` | Same arithmetic and instruction count. Its address moves across builds. |

The short case logs all five bytes in both versions. The empty case must return `InvalidInstructionData` before any of these helpers run. Success returns a little-endian u32 equal to `31 * sum(input bytes) + 7`. Logs deliberately differ for the long case.

Reference measurements from separate LiteSVM 0.18.6 simulations with register tracing enabled and the default upgradeable loader follow. Totals can change with runtime features. These are transaction totals measured independently of the profiler.

| Case | v1 CU | v2 CU | Return bytes in both builds |
| --- | ---: | ---: | --- |
| short | 1,813 | 1,844 | `73400000` |
| long | 3,180 | 4,616 | `07bf0b00` |
| empty | 194 | 194 | none, both fail |

Build from this directory with cargo-build-sbf 4.5.0 and platform-tools v1.57. Keep the release binaries containing the symbol table. The deploy directory also contains a generated keypair and must stay private.

```sh
cd regress
cargo build-sbf --arch v3 -- --locked
cp target/sbpfv3-solana-solana/release/regress.so ../regress_v1.so
cargo build-sbf --arch v3 --features v2 -- --locked
cp target/sbpfv3-solana-solana/release/regress.so ../regress_v2.so
```

## Call tree and failure cases

[torture.json](../examples/torture.json) selects a mode with the first instruction byte. These totals come from an independent LiteSVM 0.18.6 harness using `simulate_transaction` on a fresh VM per case, without register tracing or syscall wrappers. It disabled signature checks, used the upgradeable loader and set the transaction budget to 1,400,000 CU.

| Mode | Case | CU | Expected observation |
| --- | --- | ---: | --- |
| 0 | recursion | 250 | Ten recursive calls plus the initial frame, returning 10! |
| 1 | callx | 159 | Indirect call to `triple(3)` returns 9 |
| 2 | nested-cpi | 4,880 | Two self-invocations followed by one Memo invocation |
| 3 | sibling-cpi | 4,551 | Three Memo calls with 4, 128 and 256 bytes |
| 4 | builtin-cpi | 1,876 | System transfer of one lamport, no SBF child trace |
| 5 | cpi-failure | 1,512 | Memo rejects invalid UTF-8 |
| 6 | syscall-failure | 130 | Log syscall rejects an unmapped SBF address |
| 7 | panic | 168 | Explicit panic |
| 8 | exhaustion | 1,400,000 | Loop exhausts the compute meter |
| 9 | hot-loop | 300,143 | 75,000 rounds, return bytes `2f60b8d4f934611f` |
| 0 | crash | 1,400,000 | Depth 70 exceeds the VM call limit after 409 CU |
| 10 | cpi-crash | 1,400,000 | The inner invocation exceeds the VM call limit after 541 of its 1,398,676 CU |

Modes 5 through 8 and both crash cases deliberately return `ProgramFailedToComplete`. The other six cases succeed. The program is for local simulation only. Always use a metered VM.

The last two cases and `exhaustion` have identical transaction totals for different reasons. The loop uses the entire budget. In `crash`, the runtime forfeits 1,399,591 CU. In `cpi-crash`, it forfeits 1,398,135 CU inside the child. These amounts come from the runtime's per-invocation logs and exclude the cost of entering the CPI.

Rebuild from this directory with the same tools used for the regression program.

```sh
cd torture
cargo build-sbf --arch v3 -- --locked
cp target/sbpfv3-solana-solana/release/torture.so ../torture.so
```

## Upstream comparisons

[token.json](../examples/token.json) compares SPL Token with p-token at the same program ID. The mint has six decimals, supply 100 and one authority. The two initialized accounts hold 100 and 0 base units. Transfers move 10 units. MintTo creates 25 units. CloseAccount closes the empty account and sends its lamports to the signing owner. The last case uses the same address in two instruction positions.

[memo.json](../examples/memo.json) compares two Memo binaries under one test ID. This isolates binary differences from deployment addresses and loader history. It does not reproduce mainnet deployments.

Both valid Memo inputs succeed. The invalid UTF-8 case intentionally exposes a change in failure mode. LiteSVM 0.18.6 reports `InvalidInstructionData` for v1 and `ProgramFailedToComplete` for v4. Treat this case as a behavior difference when comparing CU.

All four upstream binaries are byte-for-byte copies from [LiteSVM at 2fd0138](https://github.com/LiteSVM/litesvm/tree/2fd01388223aa88c61851ddbd2d9649ce358632f/crates/litesvm/src/programs/elf). Their upstream licenses are [Apache-2.0](LICENSE-APACHE).

| File | Upstream source and license |
| --- | --- |
| `spl_memo-1.0.0.so` | [SPL Memo 1.0.0](https://github.com/solana-labs/solana-program-library/blob/memo-v1.0.0/memo/Cargo.toml), copyright 2020 Solana Foundation |
| `spl_memo-4.0.0.so` | [Pinocchio Memo 4.0.0](https://github.com/solana-program/memo/blob/a120d90/program/Cargo.toml), [build provenance](https://github.com/LiteSVM/litesvm/pull/375) |
| `spl_token-3.5.0.so` | [SPL Token 3.5.0](https://github.com/solana-labs/solana-program-library/blob/token-v3.5.0/token/program/Cargo.toml) |
| `pinocchio_token_program.so` | [p-token](https://github.com/solana-program/token/blob/main/pinocchio/program/Cargo.toml) inherits the [workspace license](https://github.com/solana-program/token/blob/main/Cargo.toml). [LiteSVM #310](https://github.com/LiteSVM/litesvm/pull/310) identifies the build directory but gives no exact upstream commit. |
