#!/usr/bin/env python3
"""Build an immutable manifest for TDX post-close .day files.

The manifest is the evidence layer for `tdx_day_import`: per-file SHA-256,
record count, first/last date, and the exact row for one target date.  It does
not touch any database and does not import anything.

Usage:
  python tools/ops/tdx_day_manifest.py \
      --vipdoc C:/new_tdx64/vipdoc \
      --date 2026-10-23 \
      --out-manifest C:/tmp/tdx_manifest_20261023.json \
      --out-rows C:/tmp/tdx_10_23.jsonl
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sqlite3
import struct
import sys
from datetime import datetime, timezone
from pathlib import Path

RECORD = 32
MARKETS = {"sh": "Shanghai", "sz": "Shenzhen", "bj": "Beijing"}


def code_from_path(path: Path) -> tuple[str, str] | None:
    stem = path.stem
    if len(stem) != 8:
        return None
    market, code = stem[:2], stem[2:]
    if market not in MARKETS or not code.isdigit():
        return None
    if market == "sh" and not code.startswith("6"):
        return None
    if market == "sz" and not (code.startswith("00") or code.startswith("30")):
        return None
    if market == "bj" and not code.startswith(("4", "8", "92")):
        return None
    return market, code


def iso_utc(ts: float) -> str:
    return datetime.fromtimestamp(ts, tz=timezone.utc).isoformat().replace("+00:00", "Z")


def parse_file(path: Path, target: str) -> tuple[dict, dict | None, list[str]]:
    data = path.read_bytes()
    anomalies: list[str] = []
    if len(data) % RECORD:
        return {
            "file": path.name,
            "bytes": len(data),
            "sha256": hashlib.sha256(data).hexdigest(),
            "records": None,
            "invalid": "size is not a multiple of 32",
        }, None, ["size is not a multiple of 32"]

    rows: list[tuple[int, float, float, float, float, float, float, int]] = []
    previous_date = 0
    for index in range(len(data) // RECORD):
        raw = data[index * RECORD : (index + 1) * RECORD]
        date_raw, open_i, high_i, low_i, close_i, amount, volume, _reserved = struct.unpack(
            "<IIIIIfII", raw
        )
        try:
            parsed = datetime.strptime(str(date_raw), "%Y%m%d").date()
        except ValueError:
            anomalies.append(f"row {index}: invalid date {date_raw}")
            continue
        if date_raw <= previous_date:
            anomalies.append(f"row {index}: date {date_raw} not increasing")
        previous_date = date_raw
        open_f, high_f, low_f, close_f = (open_i / 100.0, high_i / 100.0, low_i / 100.0, close_i / 100.0)
        if min(open_f, high_f, low_f, close_f) <= 0:
            anomalies.append(f"row {index}: non-positive price")
        if high_f + 1e-9 < max(open_f, close_f):
            anomalies.append(f"row {index}: high below open/close")
        if low_f - 1e-9 > min(open_f, close_f):
            anomalies.append(f"row {index}: low above open/close")
        if high_f + 1e-9 < low_f:
            anomalies.append(f"row {index}: high below low")
        if volume < 0 or amount < 0:
            anomalies.append(f"row {index}: negative volume/amount")
        rows.append((date_raw, open_f, high_f, low_f, close_f, float(amount), float(volume), index))

    if not rows:
        return {
            "file": path.name,
            "bytes": len(data),
            "sha256": hashlib.sha256(data).hexdigest(),
            "records": 0,
            "invalid": "no valid rows",
        }, None, anomalies or ["no valid rows"]

    first_date = str(rows[0][0])
    last_date = str(rows[-1][0])
    target_row = None
    for position, row in enumerate(rows):
        if str(row[0]) == target:
            prev_close = rows[position - 1][4] if position > 0 else None
            pct = ((row[4] / prev_close - 1.0) * 100.0) if prev_close and prev_close > 0 else None
            target_row = {
                "date": f"{target[:4]}-{target[4:6]}-{target[6:]}",
                "open": row[1],
                "high": row[2],
                "low": row[3],
                "close": row[4],
                "amount": round(row[5], 2),
                "volume_shares": row[6],
                "volume_lots": round(row[6] / 100.0, 4),
                "pct_chg": round(pct, 6) if pct is not None else None,
            }
            break

    meta = {
        "file": path.name,
        "bytes": len(data),
        "sha256": hashlib.sha256(data).hexdigest(),
        "records": len(rows),
        "first_date": f"{first_date[:4]}-{first_date[4:6]}-{first_date[6:]}",
        "last_date": f"{last_date[:4]}-{last_date[4:6]}-{last_date[6:]}",
        "mtime_utc": iso_utc(path.stat().st_mtime),
        "target_date_present": target_row is not None,
        "anomaly_count": len(anomalies),
        "anomalies": anomalies[:5],
    }
    return meta, target_row, anomalies


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--vipdoc", required=True, help="TDX vipdoc root, e.g. C:/new_tdx64/vipdoc")
    parser.add_argument("--date", required=True, help="target date as YYYYMMDD or YYYY-MM-DD")
    parser.add_argument("--out-manifest", required=True)
    parser.add_argument("--out-rows", required=True)
    parser.add_argument("--db", help="optional SQLite DB; restrict the universe to its stock_daily codes")
    parser.add_argument("--codes", help="optional comma-separated codes; overrides --db")
    parser.add_argument("--codes-file", help="optional file with one code per line; overrides --db")
    args = parser.parse_args()

    target = args.date.replace("-", "")
    if len(target) != 8 or not target.isdigit():
        parser.error("--date must be YYYYMMDD or YYYY-MM-DD")
    root = Path(args.vipdoc)
    if not root.exists():
        parser.error(f"vipdoc does not exist: {root}")

    allowed: set[str] | None = None
    universe_source = "tdx filename pattern"
    if args.codes:
        allowed = {item.strip() for item in args.codes.split(",") if item.strip()}
        universe_source = "explicit --codes"
    elif args.codes_file:
        allowed = {line.strip() for line in Path(args.codes_file).read_text(encoding="utf-8").splitlines() if line.strip()}
        universe_source = f"codes file {args.codes_file}"
    elif args.db:
        db_path = args.db
        if db_path.startswith("\\\\") or db_path.startswith("//"):
            uri = "file:////" + db_path.replace("\\", "/").lstrip("/") + "?mode=ro"
            connection = sqlite3.connect(uri, uri=True, timeout=30)
        else:
            connection = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True, timeout=30)
        connection.execute("PRAGMA query_only = ON")
        allowed = {row[0] for row in connection.execute("SELECT DISTINCT code FROM stock_daily")}
        connection.close()
        universe_source = f"stock_daily codes from {args.db}"

    files: list[dict] = []
    target_rows: list[dict] = []
    invalid: list[dict] = []
    anomalous: list[dict] = []
    seen: dict[str, str] = {}
    duplicates: list[dict] = []
    total_records = 0

    for market in MARKETS:
        day_dir = root / market / "lday"
        if not day_dir.exists():
            continue
        for path in sorted(day_dir.glob("*.day")):
            identity = code_from_path(path)
            if identity is None:
                continue
            market_code, code = identity
            if allowed is not None and code not in allowed:
                continue
            if code in seen:
                duplicates.append({"code": code, "first": seen[code], "second": str(path)})
            seen[code] = str(path)
            meta, row, anomalies = parse_file(path, target)
            meta["code"] = code
            meta["exchange"] = MARKETS[market_code]
            files.append(meta)
            total_records += meta.get("records") or 0
            if meta.get("invalid"):
                invalid.append(meta)
            if anomalies:
                anomalous.append({"file": path.name, "code": code, "count": len(anomalies), "sample": anomalies[:5]})
            if row is not None:
                target_rows.append({"code": code, "exchange": MARKETS[market_code], **row})

    missing_files = sorted(allowed - {item["code"] for item in files}) if allowed is not None else []
    missing = [
        {"code": item["code"], "exchange": item["exchange"], "last_date": item.get("last_date")}
        for item in files
        if not item.get("target_date_present")
    ]
    manifest = {
        "generated_at_utc": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
        "vipdoc": str(root),
        "target_date": f"{target[:4]}-{target[4:6]}-{target[6:]}",
        "universe_source": universe_source,
        "universe_codes": len(files),
        "universe_missing_files": missing_files,
        "files": files,
        "total_records": total_records,
        "target_rows": len(target_rows),
        "target_missing": missing,
        "duplicate_codes": duplicates,
        "invalid_files": invalid,
        "anomalous_files": anomalous,
        "ok": not duplicates and not invalid and not anomalous and not missing_files,
    }
    manifest_path = Path(args.out_manifest)
    manifest_path.parent.mkdir(parents=True, exist_ok=True)
    manifest_path.write_text(json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")
    rows_path = Path(args.out_rows)
    rows_path.parent.mkdir(parents=True, exist_ok=True)
    with rows_path.open("w", encoding="utf-8", newline="\n") as handle:
        for row in target_rows:
            handle.write(json.dumps(row, ensure_ascii=False) + "\n")

    print(
        f"files={len(files)} records={total_records} target={manifest['target_date']} "
        f"target_rows={len(target_rows)} missing={len(missing)} duplicates={len(duplicates)} "
        f"invalid={len(invalid)} anomalous={len(anomalous)} missing_files={len(missing_files)}"
    )
    if missing:
        print("missing_sample=" + json.dumps(missing[:12], ensure_ascii=False))
    print(f"manifest={manifest_path}")
    print(f"rows={rows_path}")
    return 0 if manifest["ok"] else 2


if __name__ == "__main__":
    raise SystemExit(main())
