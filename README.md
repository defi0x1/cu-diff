# cu-diff

Explains why two builds of a Solana program cost different compute units.

Give it two `.so` files and the instructions to run. It executes both in
[LiteSVM](https://github.com/LiteSVM/litesvm), assigns every compute unit to the
function, syscall or runtime penalty that spent it, and lists what changed.

```console
$ cu-diff before.so after.so --scenario scenario.json --markdown report.md
long: 3180 -> 4616 CU (+45.2%)
  instructions +1280, syscalls +156
  warning: the builds do not behave the same, different logs

     change             own CU          calls  frame
      +1285       1282 -> 2567         1 -> 1  regress::checksum
       +156         100 -> 256         1 -> 1  sol_log_ (syscall)
         -7             9 -> 2         1 -> 1  regress::log_input
         +2         393 -> 395         1 -> 1  program
```

`--markdown` also writes a report with every changed frame and the call tree of
both builds. See an [example report](docs/report.md).

## What it does

- **Measures syscalls.** Every syscall is wrapped, and the compute meter is read
  before and after the call. Prices are never estimated.
- **Accounts for everything.** Each case also runs without any instrumentation. The
  attributed units must add up to its total, or the run fails with an error.
- **Follows CPI.** A callee's cost is shown inside the call that invoked it and
  is counted once.
- **Checks behavior.** A build can be cheaper because it does less. You get a
  warning when the result, return data, accounts or logs differ.
- **Works on stripped programs.** Functions without a symbol are named after a
  hash of their code, so unchanged functions usually line up.

## Example: a hidden price

The two SPL Memo programs bundled with LiteSVM show why a total is not enough:

| Memo length | 1.0.0 | 4.0.0 | Instructions | Syscalls |
| --- | ---: | ---: | ---: | ---: |
| 5 bytes | 294 CU | 274 CU | -230 | +210 |
| 400 bytes | 475 CU | 600 CU | -385 | +510 |

Version 4.0.0 executes far fewer instructions, but it logs the memo, and
`sol_log_` is priced by length. It is cheaper for short memos and more expensive
for long ones.

Run it yourself:

```sh
cargo run --release -- fixtures/spl_memo-1.0.0.so fixtures/spl_memo-4.0.0.so \
  --scenario examples/memo.json
```

## Install

```sh
cargo install --locked --git https://github.com/defi0x1/cu-diff
```

Needs Rust 1.97.1 or newer.

For readable function names, compare builds that still have their symbols.
`cargo build-sbf` strips the file in `target/deploy`. The unstripped one is
`target/<arch>-solana-solana/release/<name>.so`.

## Scenarios

```json
{
  "program_id": "cGfHiC6Kgg3FpFZvgwGcswsCRtp4aBP2fzuXRQPizuN",
  "programs": { "<address>": "other_program.so" },
  "accounts": [
    { "pubkey": "<address>", "lamports": 1000000, "owner": "<address>", "data": "00ff" }
  ],
  "cases": [
    {
      "name": "transfer",
      "accounts": [{ "pubkey": "<address>", "signer": true, "writable": true }],
      "data": "030a00000000000000"
    }
  ]
}
```

Both builds are deployed at `program_id`. Data is hex, and program paths are
relative to the file. Each case is one instruction that starts from the same
accounts. Signatures are not checked, so you can use any address as a signer.
LiteSVM's bundled programs, such as SPL Token and Memo, are already deployed.

There are complete scenarios in [`examples`](examples).

## Library

```rust
let scenario = Scenario::load("scenario.json".as_ref())?;
let before = Harness::new(&scenario, "before.so".as_ref())?;
let after = Harness::new(&scenario, "after.so".as_ref())?;
for case in &scenario.cases {
    let diff = Diff::new(&before.run(case)?, &after.run(case)?);
    assert!(diff.root.delta() <= 0, "{} got more expensive", case.name);
}
```

## Benchmarks

`cargo bench` on an Apple M4 Pro, Rust 1.100, medians. "LiteSVM" is the same
transaction without tracing or attribution. Both use the sBPF interpreter, since
the JIT only supports x86-64.

| Case | Compute units | LiteSVM | cu-diff |
| --- | ---: | ---: | ---: |
| SPL Token `Transfer` | 4,645 | 23 µs | 98 µs |
| `regress_v2`, 256 bytes, one CPI | 4,616 | 19 µs | 61 µs |
| Arithmetic loop | 300,143 | 0.47 ms | 4.6 ms |
| Loop that runs out of units | 1,400,000 | 2.8 ms | 29 ms |

| Step | Time |
| --- | ---: |
| Deploy one build with its accounts | 2.9 ms |
| Turn a synthetic trace of 1.4M steps into a call tree | 1.6 ms |
| Compare two call trees (`Transfer`) | 2.9 µs |

cu-diff runs each case twice, once traced and once plain to check the total. Most
of the added time is the VM recording its trace, which takes 96 bytes per
instruction. cu-diff reads that trace and the program text in place, without
copying them. The call tree uses 24 bytes per frame. Memory grows with the number
of executed instructions: the loop that runs out of units peaks at about 300 MB,
nearly all of it the trace.

## How it is tested

- Totals for 19 cases are compared with numbers from a separate LiteSVM harness
  that does not share code with cu-diff.
- One [fixture](fixtures/regress/src/lib.rs) has known regressions, and the
  report must name exactly those.
- [Another](fixtures/torture/src/lib.rs) covers recursion, indirect calls, nested
  and failing CPIs, panics, crashes and running out of units.
- CI runs on x86-64, where programs go through the JIT, and on arm64.

## Limits

- Results hold for LiteSVM's runtime version and feature set. Mainnet can price
  things differently.
- A case is a single instruction. Transactions with several are not supported.
- An inlined function is part of its caller.
- Without symbols, a function that changed gets a new name. It then appears as
  one removed and one added function. The hash leaves out call targets and wide
  constants, so two functions that differ only there share a name.
- The runtime takes all remaining units when a program crashes. The report shows
  them as one separate entry, not under the function that crashed.

## Planned experiment: Rattle

[Rattle](https://github.com/anthropics/rattle) is a Rust-like language from
Anthropic in which the compiler checks proofs about your code. This repository is
plain Rust and contains no Rattle yet. The attribution step in
[`walk.rs`](src/walk.rs) is a good first candidate, because it is small, does no
I/O and has a one-line specification: every step of the trace is charged to
exactly one frame.

| What Rattle offers | What it would add here |
| --- | --- |
| `requires` and `ensures` contracts, checked at build time | The units add up for every trace a VM can produce, once "valid trace" is written down as a precondition. Today that is tested on 19 cases and checked again on each run. |
| Array indexing without a runtime check, where the index is proven | With program counters proven in range, no bounds checks in a loop that runs up to 1.4M times. |
| Several implementations that meet one specification | A faster walk could replace the simple one with a proof that the result is the same. |
| A verified backend, down to x86-64 machine code | The proof covers the compiled loop, not only its source. |

A proof would cover the attribution, not LiteSVM or the trace it records. Rattle
is also an early research preview: it is not security audited, supports only
x86-64 Linux, and takes four to six hours to build from source. So the Rust
version stays the one you install, and a Rattle version would be compared with it
on the same traces.

## License

[MIT](LICENSE). The third-party programs in `fixtures` are Apache-2.0, see
[their sources](fixtures/README.md).
