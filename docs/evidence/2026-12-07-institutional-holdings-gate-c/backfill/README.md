# InstitutionalHoldings 20-period backfill

Status: 20 / 20 periods OK (2021Q4..2026Q3), total 20,671 institutional rows.

- Provider: Eastmoney `RPT_F10_EH_FREEHOLDERS`, A shares only, rank 1..10.
- Each period: 160 A ranges + 30 B ranges + 20 legacy NQ ranges (400/420) + one
  full-market sentinel = 211 requests at 1 rps, about 210-265 s.
- `manifest.json` is the machine-readable table; `backfill.md` is the rendered
  table; `progress.log` is the run log; `<period>.jsonl` are the captured records.
- `sha256` in the manifest is SHA-256 of the JSONL file bytes. It includes
  `evidence.observed_at` and `batch_id`, so re-capturing the same period at a
  different time legitimately yields a different file hash. Compare parsed rows,
  not only the file hash.
- 2021Q4 originally failed because the full-market count included legacy
  `400xxx.NQ` / `420xxx.NQ` rows (1,962). The provider now subtracts B and NQ
  counts from the A-share sentinel; the deployed binary is `d1b18a3`.
- 2026Q3 in this backfill has the same 1,074 keys and identical parsed fields as
  the earlier Gate C snapshot (`03fb99...`); 102 rows have different raw response
  hashes because the source's per-range response bytes changed between captures,
  while shares, ratios, notice dates, holder types and ranks are identical.

Files with `*.jsonl` are delivered on the Mac share but not committed to the
repository; the manifest and this README carry their hashes.
