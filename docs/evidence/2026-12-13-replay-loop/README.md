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

## Results by round

1. `f75886ce` shared the structural and encoded-size checks. Only the internal
   call site selects the server path. Agent provider and admission validation
   still apply. The monitor now derives the insertion guard from its newest
   retained event. A valid entry always fits by itself, so front eviction
   cannot lose that guard. The two affected crates reported 71 passed and
   one pre-existing ignored test.
2. `e4522748` used exact sequence continuity to seek into both replay queues.
   The server takes a snapshot of matching Arc references under the lock.
   Live subscribers filter before materialization. The gRPC stream obtains
   owned envelopes only as polled. Publication and subscription now share
   one ordering boundary. Before the fix, a rejected local publish caused
   the next successful sequence to be 2 instead of 1. The regression passed
   after deferring sequence and telemetry updates until validation and checked
   byte accounting succeed. The targeted run reported 74 passed, one ignored.
   Nine alternating pairs against `bdfb15be` gave median times of 11.259 to
   6.304 ms (full), 10.365 to 0.174 ms (cancel), 30.534 to 2.192 µs (tail).
3. `b5c8e37c` addressed the review findings below. The targeted run reported
   77 passed, one ignored. The real loopback HTTP/2 test checks event equality,
   replay exhaustion at the acknowledged cursor, an ahead-of-stream error and
   a successful reconnect with pending configuration.

## Standards

Independent review found no new rule violation in the first two rounds.
Two pre-existing problems surfaced. First, BR-047 requires separate generations
for different applied watchlists. The server accepted changes under an old
generation and also allowed the reserved server generation. Both invalid
hellos succeeded in regression tests before the fix. Both are now rejected
before mutating replay. Second, a one-slot command queue rejected a second
handshake frame with ResourceExhausted before session cleanup was installed.
The handshake now prefixes the bounded live command stream with one ACK and
at most one pending update. This avoids a stranded session under BR-049.
The review also led to naming the workload limits.

## Spec

The requirements review identified the generation collision, linear filter
membership checks and the need for transport evidence. Round three tests now
cover these boundaries. Filters are sorted and deduplicated before locking,
and matching uses binary search with unchanged empty and exact-match semantics.
No public schema, HTTP policy, admission, production defaults or dependencies
changed. Existing live-only tests stay opt-in. No deployment or provider
load test was performed.

Across both production sections, 161 lines were removed and 119 added, a net
reduction of 42 lines from 1,464. This separates the inline test module at
`#[cfg(test)]` in events.rs. Tests grew by 350 net lines. No files or tests
were deleted. The timings measure local replay only. Outstanding streams can
retain matching events after eviction until delivery or cancellation. The
replay count and byte budgets apply to the retained log, not total process RSS.

## Verification scope

- Original working directory, including pre-existing local edits, on Windows
  with rustc 1.97.1. `cargo test --workspace --all-targets --locked --offline
  --no-fail-fast -q` passed natively with 2,358 passed, zero failed and three
  ignored across 268 targets. The nine new tests and two recovered environment
  failures account for the change from baseline. The 319 s baseline and 354 s
  final runs used different isolation and concurrent build conditions. They
  are not a performance comparison.
- `cargo fmt --all -- --check`, workspace all-target Clippy with warnings
  denied, `git diff --check` and the documentation link checker passed.
  The default parallel documentation run was interrupted due to resource
  contention. The full retry `cargo doc --workspace --no-deps --locked
  --offline -j 2` succeeded.
  The working directory's compliance script reports BR-009 because
  `crates/magic-market-composition/src/grpc_institutional_holdings.rs` was
  already untracked at the start. That file and the local check.sh edits are
  outside these commits. No registry or check was relaxed.
- A separate clean worktree at `b5c8e37c` passed `tools/compliance/check.sh`
  (78 capabilities, 29 HTTP transport entries), `tools/docs/check_links.sh`
  and the all-target tests for magic-market-monitor and magic-market-grpc-server
  (77 passed, zero failed, one existing ignored live probe). The link checker
  required a standalone rerun after Git Bash exited abnormally. The full
  workspace test count above belongs to the original working directory.

## Final comparison

The same two Windows executables were measured in nine pairs, alternating
which ran first. Use medians within each build and series. The primary
comparison ran after the builds completed. [Raw samples](samples.csv)
include both final series and round two, in execution order. The build
labels before, second and final correspond to `bdfb15be`, `e4522748`
and `b5c8e37c`. The timing loop and input size stayed constant.

| Workload | Before | Final | Change |
| --- | ---: | ---: | ---: |
| Deliver all 4,096 | 33.101 ms | 17.514 ms | 1.89× faster |
| Deliver one then cancel | 27.242 ms | 0.295 ms | 92.46× faster |
| Resume for the final event | 57.544 µs | 3.407 µs | 16.89× faster |
| Process peak working set | 18.24 MiB | 12.26 MiB | 32.77% lower |

The working set is the maximum observed Windows PeakWorkingSet64 per
test process, sampled with a 2 ms wait between polls. This includes setup,
runtime and all workloads. It is an estimate, not a heap allocation count.
The earlier comparison during concurrent compilation gave 44.109 to 22.265 ms,
41.953 to 0.397 ms and 68.877 to 4.260 µs. Differences across series show
why an absolute production speedup cannot be inferred. No production QPS,
cloud spend, token costs or package size savings were measured.

## Supplement for requirement 6, operator experience

The Windows CLI review followed the three rounds above. The original local
release executables returned exit codes 1 (Agent) and 2 (Monitor) for
`--help`. The Monitor also printed a 998-character usage line. Both rebuilt
debug programs now accept standalone `-h` and `--help` without credentials
or terminal discovery. The 38 Monitor options fit within 80 columns and
the 13 Agent options within 75. No browser application was present.

The leading `--check-config` flag exercises startup argument validation only.
The Agent checks the token variable, URI and TLS option combination. Neither
program connects or starts the monitor in this mode. Success diagnostics go
to stderr. Certificate files, credentials at the remote server and live TDX
readiness still need runtime checks. The PowerShell workflow is documented
in docs/DEPLOYMENT.md.

The two affected crates passed 49 tests before and 56 after, including seven
process tests. The latter run had zero failures and zero ignored tests.
Run `cargo test -p magic-market-monitor-server -p magic-market-tdx-agent
--all-targets --locked --offline`. Formatting, Clippy with warnings denied
for both crates and documentation links passed. The workspace-wide figures
above predate this supplement. No release binary was replaced.
