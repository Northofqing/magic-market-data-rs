# Eastmoney InstitutionalHoldings admission evidence

- Provider: `magic-eastmoney-rs` / `Eastmoney`
- Admission constant: `INSTITUTIONAL_HOLDINGS_ADMITTED`
- Source: `RPT_F10_EH_FREEHOLDERS`
- Host: `datacenter-web.eastmoney.com` (already allowlisted)
- Path: `/api/data/v1/get`
- Request shape: `source=HSF10&client=PC`, `pageSize=2500`, `SECUCODE` range filter
- Report period under test: `2026-09-30`

## Live probe

Command:

```bash
cargo run -p magic-eastmoney-rs --example institutional_holdings_probe -- 2026-09-30
```

Result (post-fix run):

- `records=1074`, `complete=true`
- `Social=746`, `BasicPension=190`, `PensionProduct=138`
- `batch_id=Eastmoney:institutional-holdings:2026-09-30:<observed_at>`
- A-share ranges: 160 blocks (000/001/002/003, 300/301/302, 600/601/603/605, 688/689, 920)
- B-share ranges: 30 blocks (200/201/900), used only for the sentinel subtraction
- Sentinel: full-market count minus B-share counts equals the sum of A-share range rows;
  a mismatch fails the snapshot instead of returning a short page.

The deployed `d1b18a3` probe makes 211 requests (160 A + 30 B + 20 legacy NQ
+ 1 full-market sentinel) through the
provider's fixed 1 request/second pacing.

## Boundaries

- A shares only; B shares (200/201/900) are excluded from the result.
- `HOLDER_RANK` 1..10 only; source rows at 11..20 are dropped.
- `NOTICE_DATE` is the record `update_date`; `UPDATE_DATE` is `source_at`.
- The record PIT key is `(instrument, report_date, rank, holder_name)` because
  `HOLDER_CODE` is null for individual holders and `MXID` is not a row identity.
- Raw page bytes are hashed into `raw_sha256`; raw bytes are retained server-side,
  not embedded in the gRPC record.

## Repeated live and serial probes

The four runs below were captured before the final `observed_at` UTC normalization; the
current provider emits UTC (`Z`) for `evidence.observed_at` and keeps `source_at` at
`+08:00`. All four post-fix runs on 2026-12-07 returned the same result
(`records=1074`, `Social=746`, `BasicPension=190`, `PensionProduct=138`,
`complete=true`):

| Run | observed_at (+08:00) | batch |
| --- | --- | --- |
| 1 | 12:24:35 | `Eastmoney:institutional-holdings:2026-09-30:2026-12-07T12:24:35+08:00` |
| 2 (serial 1) | 12:27:52 | `...T12:27:52+08:00` |
| 3 (serial 2) | 12:31:08 | `...T12:31:08+08:00` |
| 4 (serial 3) | 12:34:23 | `...T12:34:23+08:00` |

Runs 1-2 are the independent live probes; runs 2-4 are the three serial calls.
The provider's 1 request/second pacing was in effect for every run.

## Gate C provider evidence

- Full-record comparison on 2026-09-30: 1,074 provider records were matched
  against the raw A-share partition snapshot (`55,729` rows). Result:
  `missing raw keys = 0`, `field mismatches = 0` across `shares`,
  `update_date` (= `NOTICE_DATE`), `evidence.source_at` (= `UPDATE_DATE`),
  `free_float_ratio` and `rank`.
- Family counts: `social 746/598`, `basic_pension 190/175`,
  `pension_product 138/127` (rows/stocks), `rank>10 = 0`.
- `2026-12-31` probe returns typed `ReportNotPublished` (mapped to gRPC
  `FAILED_PRECONDITION`, reason `report_not_published`, retryable=true).
- gRPC end-to-end pagination and deployment are still Gate C/D work; the
  cursor and page-bound logic has unit coverage.

Older periods also carry legacy NEEQ rows (`400xxx.NQ` A-share, `420xxx.NQ`
B-share). They are not Shanghai/Shenzhen A shares; the sentinel subtracts their
counts alongside B shares. Measured 2021Q4: full 47,775 − B 952 − NQ 1,962 =
44,861 A-share rows, matching the range sum; the fixed scan returns 810
institutional rows.

The classification rule is versioned as `holder-type-v1` and every record
carries that value; a rule change must use a new version and a new batch.

## Snapshot request optimization (repository, not yet deployed)

The current repository pushes `(HOLDER_RANK<=10)` into every source query and
uses 200-code range blocks, where the rank filter guarantees at most 2,000 rows
per page (under `pageSize=2500`). Requests fall from 211 to 106 (80 A + 15 B +
10 NQ + 1 sentinel). Measured 2026Q3: 210 s -> 107 s; 2021Q4: 211 s -> 106 s,
with identical shares, ratios, notice dates, holder types and ranks. The parser
also consumes each page directly into the deduped map instead of retaining all
55k raw rows, so peak memory is one page plus the output records. The composition
cache now stores `Arc<InstitutionalSnapshot>`, releases the cache mutex before the
cold source fetch, and prunes expired entries (`ff81a39`); page reads no longer
clone 1,074 records and a two-minute fetch no longer blocks other requests. The
cache is keyed by report date and the provider always fetches all three holder
families, so every holder subset shares one cold snapshot (`edc1cf7`). A local
gRPC probe measured social-only cold 106.2 s (500+246), then all-types page1
0.7 s and pages2-3 1.5 s with 1,074 distinct records. These changes are
committed but the live server is still `d1b18a3` until the next release.

## Gate C gRPC end-to-end

A local debug server was started from the Gate B commit plus the provider-registry
startup fix (`4cbb94f`), bound to `10.211.55.3:50071` with the existing mTLS
material and a 900 s blocking deadline. `InstitutionalHoldings` with
`limit=500` returned:

| Page | Records | complete | next_cursor |
| --- | ---: | --- | --- |
| 1 | 500 | false | present |
| 2 | 500 | false | present |
| 3 | 74 | true | null |

`selected_provider=Eastmoney`; the three pages contained 1,074 distinct
`(exchange, code, rank, holder_name)` keys. Error probes on the same server:

- `report_date=2026-12-31` → gRPC `FAILED_PRECONDITION`; server log
  `stage=report_not_published`, `code=FailedPrecondition`.
- `limit=1001` → gRPC `INVALID_ARGUMENT`.
- empty `holder_types` → gRPC `INVALID_ARGUMENT`.

Gate D (bundle rebuild, deployment, Mac re-pin) remains pending.
