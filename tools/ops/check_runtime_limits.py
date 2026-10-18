#!/usr/bin/env python3
"""Fail if the live runtime start script drops below the contract-required limits.

The research-document contract allows 32 MiB PDF bodies; the gRPC server must
therefore encode and accept at least that payload. These values live in the
runtime start script, which is not part of the repository, so this check makes
the drift visible instead of silently regressing to the old 512 KiB limit.

Usage:
    python tools/ops/check_runtime_limits.py [path-to-start.ps1]
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

MIB = 1024 * 1024
REQUIRED = {
    "max-decoding-bytes": 1 * MIB,   # inbound requests stay small
    "max-encoding-bytes": 32 * MIB,  # research PDF bodies
    "max-payload-bytes": 32 * MIB,   # registry/provider payload gate
}


def main() -> int:
    path = Path(sys.argv[1]) if len(sys.argv) > 1 else Path.home() / ".magic-market-data" / "runtime" / "start.ps1"
    if not path.is_file():
        print(f"runtime start script not found: {path}", file=sys.stderr)
        return 2
    text = path.read_text(encoding="utf-8", errors="replace")
    failures = []
    for flag, minimum in REQUIRED.items():
        match = re.search(rf'"--{re.escape(flag)}",\s*"?(\d+)"?', text)
        if not match:
            failures.append(f"{flag}: missing from {path.name}")
            continue
        actual = int(match.group(1))
        if actual < minimum:
            failures.append(f"{flag}: {actual} < required {minimum}")
        else:
            print(f"ok {flag}={actual}")
    if failures:
        for failure in failures:
            print(f"FAIL {failure}", file=sys.stderr)
        return 1
    print(f"runtime limits satisfy the 32 MiB research-document contract ({path})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
