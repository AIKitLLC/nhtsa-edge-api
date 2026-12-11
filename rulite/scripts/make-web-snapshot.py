#!/usr/bin/env python3
"""Package live-only subsets from a built rulite snapshot directory.

Reads the snapshot's MANIFEST, copies only the files it references,
and (with --tables) keeps only the given table ids, writing a
filtered MANIFEST (header, epoch, and the kept tables' lines, in
original order). Always writes files.json — the list of snapshot
files the web demo fetches — next to the MANIFEST.

Usage:
    make-web-snapshot.py SRC DST [--tables 1,2,3]

The web demo subset is tables 1,2,3,4,5,12,13,17 (makes, models,
wmi, wmi_makes, wmi_schemas, valid_chars, wmi_checkdigit,
vin_descriptors): 8 of 17 tables, 4,461,804 live bytes for the
vPICList_lite_2026_11 dump.
"""
import argparse
import json
import os
import shutil
import sys


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("src")
    ap.add_argument("dst")
    ap.add_argument(
        "--tables",
        default="",
        help="comma-separated table ids to keep (default: all)",
    )
    args = ap.parse_args()

    keep = {int(x) for x in args.tables.split(",") if x} or None
    lines = open(os.path.join(args.src, "MANIFEST")).read().splitlines()
    os.makedirs(args.dst, exist_ok=True)

    out_lines, files = [], []
    for ln in lines:
        parts = ln.split()
        if not parts:
            continue
        kind = parts[0]
        if kind in ("RULITE-MANIFEST", "epoch", "end"):
            out_lines.append(ln)
            continue
        # Table-scoped lines carry the table id as parts[1].
        try:
            tid = int(parts[1])
        except (IndexError, ValueError):
            continue
        if keep is not None and tid not in keep:
            continue
        out_lines.append(ln)
        if kind == "col":
            files.append(parts[4])
            if parts[5] != "-":
                files.append(parts[5])
        if kind == "aggstate":
            files.append(parts[3])

    total = 0
    for name in sorted(set(files)):
        shutil.copy2(os.path.join(args.src, name), os.path.join(args.dst, name))
        total += os.path.getsize(os.path.join(args.dst, name))
    with open(os.path.join(args.dst, "MANIFEST"), "w") as fh:
        fh.write("\n".join(out_lines) + "\n")
    total += os.path.getsize(os.path.join(args.dst, "MANIFEST"))
    with open(os.path.join(args.dst, "files.json"), "w") as fh:
        json.dump({"files": sorted(set(files))}, fh, indent=1)
    print(f"{args.dst}: {len(set(files))} files, {total} bytes live")
    return 0


if __name__ == "__main__":
    sys.exit(main())
