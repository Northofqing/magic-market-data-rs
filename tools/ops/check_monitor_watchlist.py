#!/usr/bin/env python3
"""Fail when the live monitor watchlist drifts from the checked-in list.

The watchlist and its capacity live in the unversioned monitor argument file
next to the runtime binaries. This check keeps the deployed pool reviewable and
catches a capacity that is smaller than the list.

Usage:
    python tools/ops/check_monitor_watchlist.py [path-to-args.json]
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def read_expected(path: Path) -> list[str]:
    instruments = []
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        instruments.append(line)
    return instruments


def main() -> int:
    args_path = Path(sys.argv[1]) if len(sys.argv) > 1 else Path.home() / ".magic-market-data" / "runtime" / "bin" / "magic-market-monitor-server.args.json"
    if not args_path.is_file():
        print(f"monitor args file not found: {args_path}", file=sys.stderr)
        return 2
    args = json.loads(args_path.read_text(encoding="utf-8"))
    try:
        watchlist = args[args.index("--watchlist") + 1]
        capacity = int(args[args.index("--max-instruments") + 1])
    except (ValueError, IndexError):
        print("monitor args lack --watchlist or --max-instruments", file=sys.stderr)
        return 2
    live = [item for item in watchlist.split(",") if item]
    expected = read_expected(HERE / "monitor_watchlist.txt")
    problems = []
    if sorted(live) != sorted(expected):
        missing = sorted(set(expected) - set(live))
        extra = sorted(set(live) - set(expected))
        problems.append(f"watchlist drift: missing={missing} extra={extra}")
    if capacity < len(live):
        problems.append(f"capacity {capacity} < live watchlist {len(live)}")
    if problems:
        for problem in problems:
            print(f"FAIL {problem}", file=sys.stderr)
        return 1
    print(f"monitor watchlist matches ({len(live)} instruments, capacity {capacity})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
