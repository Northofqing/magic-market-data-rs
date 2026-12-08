# Three-round optimization loop (2026-12-08)

Baseline commit: `69e858f`. Optimization commits: `578b5e2`, `ff81a39`,
`edc1cf7`, `ca9fb38`, `60ee367`, `307436d`.

## Baseline

- Workspace: 41 crates, 616 Rust files, 221,570 Rust lines.
- 1,485 library tests; full `cargo test --workspace --lib` took 6m35s and all
  reported `ok`.
- Production `unwrap()` in the audited request paths (`app.rs`,
  `service/lib.rs`, `grpc_production.rs`, TDX client/adapter): 0. The 8,699
  `unwrap()` matches are overwhelmingly tests.
- 29 `unsafe` blocks, all confined to the Windows TDX native bridge FFI.
- No `TODO!` / `FIXME`.
- InstitutionalHoldings cold snapshot: 211 requests, 210 s for 2026Q3 and
  211 s for 2021Q4 at 1 rps.

## Round 1 — audit and redundancy

Findings that mattered:

1. The A-share scan used 100-code blocks and did not push `HOLDER_RANK<=10`
   into the query. The source was returning ranks 11..20, so blocks had to stay
   small; requests were higher than necessary.
2. `fetch_snapshot` retained all 55k raw `serde_json::Value` rows in a `Vec`
   before parsing, inflating peak memory per request.
3. The composition cache cloned all 1,074 records on every page read, cloned
   the snapshot again on insert, held the cache mutex across the ~106-210 s
   cold fetch, and never removed expired entries.
4. The cache key included holder types, so a social-only request and a later
   all-types request triggered two complete full-market fetches.

The requested 50% deletion was rejected as unsafe for functionality: ~half the
tree is tests, and the rest is 68 admitted operations across 41 provider/
service crates. Deleting half would remove admitted capabilities, not
redundancy. The actual deletion was the now-unused 100-code range helper; the
loop targeted redundant work and retained state instead.

## Round 2 — performance and logic

- `578b5e2`: push `(HOLDER_RANK<=10)` into the full, range, B and NQ queries;
  widen blocks to 200 codes (at most 2,000 rank<=10 rows per page, under
  `pageSize=2500`). Requests: **211 -> 106** (80 A + 15 B + 10 NQ + 1
  sentinel). Measured:
  - 2026Q3: 210 s -> **107 s**, 1,074 rows, business fields identical.
  - 2021Q4: 211 s -> **106 s**, 810 rows.
- Same commit: parse each page directly into the deduped map instead of
  retaining all pages. Peak memory is now one page plus the output records.
- `ff81a39`: cache `Arc<InstitutionalSnapshot>`; no full-record clone per page;
  release the mutex before the cold fetch; reuse a concurrent fresh entry;
  prune expired entries.
- `edc1cf7`: cache by report date, fetch all three holder families once, filter
  at page time. Local gRPC probe:
  - social-only cold: 106.2 s, 500 + 246 rows, complete on page 2;
  - all-types page1 after that: 0.7 s, 500 rows;
  - all-types pages 2-3: 1.5 s, 500 + 74 rows, 1,074 distinct.
- `ca9fb38`: assert the 106-request budget in a test.
- Local three-page gRPC probe against the optimized tree: 500/false,
  500/false, 74/true, 1,074 distinct, rule version `holder-type-v1`.

## Round 3 — independent review and regression

Reviewed the full diff `69e858f..HEAD`. Checked:

- rank filter is applied consistently to the full count, A/B/NQ counts and
  range pages; 2026Q3 and 2021Q4 outputs match the baseline business fields;
- cursor offsets now index the holder-filtered list while the cursor still
  binds report date + holder set + batch id;
- Arc cache cannot move records out of the snapshot; output strings are cloned
  only (three small strings per page);
- expired entries are pruned on lookup and insert, bounding the cache;
- no new production `unwrap`, `unsafe`, or panic path.

Regression evidence:

- `cargo test -p magic-eastmoney-rs`: 242 passed.
- `cargo test -p magic-market-composition`: 281 passed.
- `cargo test --workspace --lib`: 1,485 tests, all ok, 6m35s.
- `cargo clippy --workspace --all-targets -- -D warnings`: passed (1m22s).
- `cargo fmt --all -- --check`, docs link check, compliance check: passed.

## Limits

- **100x cold-path speed is not physically available here.** The source is
  deliberately paced at 1 rps; the floor is 106 requests ≈ 106 s. A 100x
  cold-path claim would require bypassing the admitted rate limit or the
  sentinel/range completeness proof. The warm path is ~150x faster
  (106 s -> 0.7 s) for repeated and holder-subset requests.
- **50% deletion is not compatible with functional completeness.** No dead
  provider/operation was found; deleting half the tree would delete tests or
  admitted APIs. The loop removed redundant work and state instead.
- The optimized code is committed but **not deployed**: live remains `d1b18a3`
  with bundle `2026-12-07.2`. A new release/bundle/re-pin is required to make
  the 106-request path live.
