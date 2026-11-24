#!/usr/bin/env python3
"""Read or edit the TDX self-selected block file (T0002/blocknew/zxg.blk).

The file is a CRLF text list of `<market><six-digit code>` entries. Market
prefix 1 is Shanghai and 0 is Shenzhen. The Beijing prefix is NOT verified on
the installed client, so BJ entries are rejected instead of guessed.

Writes are atomic (temp file in the same directory + os.replace) and always
keep a timestamped backup under blocknew/watchlist-backups/ before the first
change. The tool never touches zxgmore.dat or any other TDX file.

Usage:
  python tools/ops/tdx_watchlist.py list
  python tools/ops/tdx_watchlist.py add --stock SH:600519 --stock SZ:000001
  python tools/ops/tdx_watchlist.py remove --stock SH:600519 --dry-run
  python tools/ops/tdx_watchlist.py add --stock SZ:000001 --tdx-home C:/new_tdx64

Exit codes: 0 ok, 2 usage/validation error, 3 file/layout error.
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
from datetime import datetime
from pathlib import Path

MARKET_PREFIX = {"SH": "1", "SZ": "0"}
PREFIX_MARKET = {value: key for key, value in MARKET_PREFIX.items()}
ENTRY = re.compile(r"^[0-9]\d{6}$")
CANDIDATE_HOMES = (
    Path(r"C:\new_tdx64"),
    Path.home() / "new_tdx64",
    Path(r"C:\tdx"),
)


def fail(message: str, code: int = 3) -> "NoReturn":
    print(message, file=sys.stderr)
    raise SystemExit(code)


def discover_home(explicit: str | None) -> Path:
    if explicit:
        home = Path(explicit)
        if not (home / "T0002" / "blocknew" / "zxg.blk").is_file():
            fail(f"not a TDX home with T0002/blocknew/zxg.blk: {home}")
        return home
    found = [home for home in CANDIDATE_HOMES if (home / "T0002" / "blocknew" / "zxg.blk").is_file()]
    if len(found) == 1:
        return found[0]
    if not found:
        fail("TDX watchlist not found; pass --tdx-home <install dir>")
    fail("multiple TDX homes found; pass --tdx-home: " + ", ".join(str(home) for home in found))


def parse_stock(spec: str) -> str:
    exchange, _, code = spec.partition(":")
    exchange = exchange.strip().upper()
    code = code.strip()
    if exchange == "BJ":
        fail("Beijing market prefix is unverified on this client; refusing to guess", 2)
    if exchange not in MARKET_PREFIX:
        fail(f"unknown exchange {exchange!r}; use SH or SZ", 2)
    if not re.fullmatch(r"\d{6}", code):
        fail(f"stock code must be six digits: {code!r}", 2)
    return MARKET_PREFIX[exchange] + code


def display(entry: str) -> str:
    market = PREFIX_MARKET.get(entry[:1])
    return f"{market}:{entry[1:]}" if market else f"?:{entry}"


def read_entries(path: Path) -> list[str]:
    raw = path.read_bytes()
    try:
        text = raw.decode("ascii")
    except UnicodeDecodeError as error:
        fail(f"watchlist is not ASCII ({error}); refusing to rewrite it")
    lines = text.split("\r\n")
    entries = [line for line in lines if line]
    for entry in entries:
        if not ENTRY.fullmatch(entry):
            fail(f"unrecognized watchlist entry {entry!r}; refusing to rewrite it")
    return entries


def tdx_running() -> bool:
    try:
        completed = subprocess.run(["tasklist"], capture_output=True, timeout=10)
    except (OSError, subprocess.SubprocessError):
        return False
    return b"tdxw.exe" in completed.stdout.lower()


def write_entries(path: Path, entries: list[str]) -> Path:
    backup_dir = path.parent / "watchlist-backups"
    backup_dir.mkdir(exist_ok=True)
    stamp = datetime.now().strftime("%Y%m%d-%H%M%S")
    backup = backup_dir / f"zxg-{stamp}.blk"
    shutil.copy2(path, backup)
    data = "".join(entry + "\r\n" for entry in entries).encode("ascii")
    temporary = path.with_name(path.name + ".tmp")
    with open(temporary, "wb") as handle:
        handle.write(data)
        handle.flush()
        os.fsync(handle.fileno())
    os.replace(temporary, path)
    return backup


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("list", "add", "remove"))
    parser.add_argument("--stock", action="append", default=[], help="EXCHANGE:CODE, repeatable")
    parser.add_argument("--tdx-home", default=None)
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()

    home = discover_home(args.tdx_home)
    path = home / "T0002" / "blocknew" / "zxg.blk"
    entries = read_entries(path)

    if args.action == "list":
        for entry in entries:
            print(display(entry))
        return 0

    if not args.stock:
        fail("add/remove requires at least one --stock", 2)
    stocks = [parse_stock(spec) for spec in args.stock]
    if args.action == "add":
        additions: list[str] = []
        for stock in stocks:
            if stock not in entries and stock not in additions:
                additions.append(stock)
        planned = entries + additions
    else:
        planned = [entry for entry in entries if entry not in set(stocks)]

    if planned == entries:
        print("no change")
        return 0
    if args.dry_run:
        print("would write " + str(len(planned)) + " entries:")
        for entry in planned:
            print(display(entry))
        return 0

    if tdx_running():
        print(
            "warning: TdxW.exe is running; Ctrl+R does not reload zxg.blk. Fully exit and "
            "restart the client to see the change, and note it may overwrite this file on "
            "its next watchlist edit",
            file=sys.stderr,
        )
    backup = write_entries(path, planned)
    print(f"wrote {len(planned)} entries; backup {backup}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
