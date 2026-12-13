# Event delivery review, 2026-12-13

## Baseline and design

The checkout started at `3e56ad4` with local edits, including composition,
server configuration, transport tests and the compliance script. Verification
includes those edits. The optimization commits exclude them. The workspace
contains 41 Rust crates. Identical tracked blobs were evidence logs, an empty
temporary file already removed locally and three independent provider tests.
Preserve the evidence and tests. There is no browser application in this tree.

The initial offline workspace all-target run reported 2,347 passed, 2 failed
and 3 ignored across 268 targets. Both Windows EMQuant fixture workers failed
to resolve Cargo home inside the sandbox. Both passed unchanged in the native
environment with `cargo test --offline --locked -p magic-market-composition
--lib windows_raw_bridge_public_contract`. Counts exclude nested worker output.

Keep the BR-044/045/047/049/057 boundaries, public APIs, wire types, provider
admission, configured limits and explicit failure codes. The work is internal.

1. Consolidate envelope checks without broadening the trusted publisher path.
   Remove redundant mutable sequence state in the monitor. Verify with the
   existing server and monitor suites.
2. Exploit contiguous sequences for cursor lookup. Share immutable events
   across replay and live delivery, materializing only delivered wire values.
   Check failed publications, eviction, lag and cancellation.
3. Review both diffs against the rules and user requirements. Exercise the
   real loopback gRPC transport and rerun the workspace gates.

## Measurement

The baseline test uses the actual in-process MarketEventService Replay handler
and consumes its stream. It checks sequence, exact payload and end of stream
where applicable. Synthetic input is 4,096 events of 1,024 JSON bytes each,
with an 8 MiB encoded budget. No upstream calls or production data are involved.
Each process runs three full reads, five first-item cancellations and 200
single-item tail reads after sequence 4,095. Setup is outside timed regions.

Build with `cargo rustc --locked --offline -p magic-market-grpc-server --bin
magic-market-grpc-server --profile test -- -C opt-level=3` and run the resulting
test binary with `bounded_replay_workloads --nocapture`. Only the server crate
gets the explicit optimization override. No network or serialization timing
is implied. Seven initial runs before implementation gave medians of 13.713 ms,
12.112 ms and 39.912 µs respectively.
