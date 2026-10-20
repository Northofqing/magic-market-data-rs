# 2026-10-20 query_failure seam record — evidence

Context: the 2026-10-20 auction window (09:25-09:30 +08:00) delivered ten op 61
`provider_response_invalid` replies to the Mac with correct ErrorDetail
trailers while `grpc-server.stderr.log` held no matching `provider_failure`
line (per-minute line counts in 01:20-01:40Z are exactly the 11 metric lines).
A direct mTLS reproduction of the identical refusal does emit
`provider_failure`, so the arm record alone cannot be the operator's witness.

Change (commit 1c090cb): the shared `query()` wrapper writes one bounded
`query_failure` record for every refused query (except caller-owned
`InvalidArgument`), decoded from the same trailer the caller receives.

Receipts:
- `gethealth-identity.json` — four build-identity fields after cutover.
- `probes.txt` — RealtimeQuotes positive probe and the op 61 typed rejection.
- `log-lines.txt` — both records written for that rejection: the retained
  `provider_failure` arm line and the new `query_failure` seam line.

Gates: fmt; workspace tests 2246 passed / 0 failed / 3 ignored
(`--lib --bins --tests`; workspace-wide `cargo test` hits the pre-existing
same-name `live_probe` example collision on Windows); doc tests 37 ok;
workspace clippy clean; `cargo check --all-features`; link check; compliance.
Coverage evidence deferred (no `MAGIC_COVERAGE_JSON`).
