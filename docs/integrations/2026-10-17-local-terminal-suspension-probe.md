# Local-terminal suspension observation probe (2026-10-17)

Scope: bounded, read-only `get_more_info` scan of the complete A-share universe
from the running `TdxW.exe` (vendor TQ-Local HTTP, `http://127.0.0.1:17709/`),
plus one announcement cross-check. Diagnostic evidence only until recorded in
the admission registry; no storage, no inference.

## Method

- Universe: `get_stock_list {"market":"5","list_type":0}` -> 5,581 canonical
  A-share identities.
- Per identity: `get_more_info {"stock_code":"<code>.<SH|SZ|BJ>"}`; read only
  `TPFlag`, `StopJYDate_Recent`, `HqDate`.
- Transport: loopback only, one serial HTTP connection, 8 s per-request timeout,
  no proxy, no retry of non-transport failures.
- Runtime: 163 s total, 0 transport errors, 0 RPC errors, 0 responses missing
  `TPFlag`.

## Result

- `TPFlag="1"` (suspended): 14 instruments.

| instrument | StopJYDate_Recent | HqDate |
| --- | --- | --- |
| 000016.SZ | 20260904 | 20261016 |
| 002388.SZ | 20261008 | 20261016 |
| 002717.SZ | 20261013 | 20261016 |
| 002731.SZ | 20260901 | 20261016 |
| 300773.SZ | 20261008 | 20261016 |
| 301314.SZ | 20261013 | 20261016 |
| 001381.SZ | 0 | 20261016 |
| 301718.SZ | 0 | 20261016 |
| 600293.SH | 20260929 | 20261016 |
| 601059.SH | 20260915 | 20261016 |
| 601198.SH | 20260915 | 20261016 |
| 688496.SH | 20260911 | 20261016 |
| 920285.BJ | 0 | 20261016 |
| 920296.BJ | 0 | 20261016 |

- `TPFlag="0"` with a non-zero `StopJYDate_Recent`: 494 instruments — the
  vendor field is historical ("most recent suspension date"), not a current
  suspension flag. This separation is what makes `TPFlag` the current-state
  field.
- 4 of the 14 suspended instruments report `StopJYDate_Recent="0"` (no recorded
  start date). The normalized contract keeps that as `last_suspension_date=null`
  while `suspended=true`; it never substitutes the local date.
- `HqDate="20261016"` for every row (last trading day; the probe ran on a
  Saturday).

## Cross-check (independent source)

`Announcements` (Cninfo) for `000016.SZ`, 2026-08-20 .. 2026-10-16, returned
titles including `关于公司股票停牌的进展公告` (repeated) and
`关于本次终止上市事项的停牌公告`; the instrument is suspended pending
delisting, matching `TPFlag="1"` and `StopJYDate_Recent="20260904"`.

## Semantics adopted

- `TPFlag="1"` -> `suspended=true`; `TPFlag="0"` -> `suspended=false`; any other
  value, missing field or non-zero `ErrorId` -> typed failure, no event.
- `StopJYDate_Recent="YYYYMMDD"` -> suspension start date; `"0"` -> null.
- `HqDate` -> `status_date` (vendor quote date), never the local calendar date.
- Observation time is the local fetch time; the vendor response carries no
  source timestamp.

## Limits

- Current observation only: historical suspension for arbitrary dates is not
  reconstructible from this family and is never inferred.
- Vendor field documentation is not public for these two fields; the semantics
  above rest on the 14-sample state split plus one announcement cross-check.
- Terminal version observed: `TdxW.exe` compatible profile per
  `tdx-local-terminal-compatibility.tsv`; schema re-validation remains required
  after any terminal replacement (BR-043).

## Serial load evidence (3 passes)

After the market-wide scan, the same 14 suspended instruments were read three
times in sequence over one persistent loopback connection (42 requests,
~1 s per pass, zero errors). Every pass returned identical
`TPFlag`/`StopJYDate_Recent`/`HqDate` tuples, so the family is stable under
serial repeated reads and does not depend on request ordering.
