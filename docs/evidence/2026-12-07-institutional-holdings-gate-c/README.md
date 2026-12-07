# InstitutionalHoldings Gate C evidence (2026-12-07)

Status: provider-level Gate C and gRPC pagination/error probes passed. Gate D
deployed on 2026-12-07 (`d1b18a3`, bundle `2026-12-07.2`); Mac re-pin/adapter
and the 20-quarter backfill manifest remain.

## Snapshot

- File: `provider-records.jsonl` (1,074 JSONL records)
- SHA-256: `03fb99da5f25417aea185f7fa5246e41f1a4691a85d23b9d388864e794639ee1`
- Batch: `Eastmoney:institutional-holdings:2026-09-30:2026-12-07T06:25:08+00:00`
- Observed at: `2026-12-07T06:25:08+00:00`
- Source `UPDATE_DATE` ceiling: `2026-11-13T00:00:00+08:00`
- Report period: `2026-09-30`; A shares only; rank 1..=10
- Families: social 746 rows / 598 stocks; basic pension 190 / 175; pension
  product 138 / 127; total 1,074 rows / 763 distinct stocks (family stock
  counts sum to 900 because one stock can carry more than one family).
- Every record carries `holder_type_rule_version=holder-type-v1`.

## Raw comparison

The frozen 2026Q3 A-share range snapshot (`partition_2026Q3.json`, 55,729
rows) was matched by `(code, rank, holder_name)`:

- provider records: 1,074
- missing raw keys: 0
- field mismatches: 0 (`HOLD_NUM`, `HOLDER_RANK`, `NOTICE_DATE`,
  `UPDATE_DATE`, `FREE_HOLDNUM_RATIO / 100`)
- maximum ratio difference: 0.0

`field-comparison-20-rows.md` / `.json` contain the requested 20-row
field-by-field sample. `basic-pension-154-to-175.md` lists the 21 stocks whose
basic-pension rows were first disclosed on 2026-10-31 (154-stock early
snapshot → 175 final).

## gRPC end-to-end

Local debug server on `10.211.55.3:50071`, mTLS, `limit=500`:

| Page | Records | complete | next_cursor |
| --- | ---: | --- | --- |
| 1 | 500 | false | present |
| 2 | 500 | false | present |
| 3 | 74 | true | null |

`selected_provider=Eastmoney`; 1,074 distinct
`(exchange, code, rank, holder_name)` keys; first record carries
`holder_type_rule_version=holder-type-v1`; null `free_float_ratio` count is 0.

## Error probes

See `error-probes.md`: `2026-12-31` → `FAILED_PRECONDITION` with server
`stage=report_not_published`; `limit=1001` and empty `holder_types` →
`INVALID_ARGUMENT`.

## 20-quarter backfill

Completed 20/20 periods (2021Q4..2026Q3), 20,671 institutional rows. The
manifest, rendered table and per-period hashes are in `backfill/`; JSONL captures
are delivered on the Mac share. The run found and fixed the legacy NQ 400/420
sentinel gap (deployed as `d1b18a3`).

## Delivered

- Gate D deployed (`d1b18a3`, bundle `2026-12-07.2`); Mac re-pin/adapter and a
  >=300 s first-call deadline remain Mac-side actions.
