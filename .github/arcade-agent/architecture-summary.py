#!/usr/bin/env python3
"""Append the arcade-agent architecture report to the job summary.

Reads the JSON written by arcade-agent (arcade_analysis_results.json in the
workspace, or the path given as argv[1]) and writes a short Markdown summary
plus a one-line credit link to GITHUB_STEP_SUMMARY. Report-only: any problem
is logged as a warning and the step still exits 0.
"""
import json
import os
import sys
from pathlib import Path

CREDIT = (
    '<sub>Architecture report by <a href="https://github.com/tuannx/arcade-agent-action">'
    "arcade-agent</a> \u00b7 deterministic architecture drift on every PR</sub>"
)


def find_results() -> Path | None:
    candidates = []
    if len(sys.argv) > 1 and sys.argv[1]:
        candidates.append(Path(sys.argv[1]))
    candidates.append(Path("arcade_analysis_results.json"))
    runner_temp = os.environ.get("RUNNER_TEMP")
    if runner_temp:
        candidates.append(Path(runner_temp) / "arcade-out" / "pkg.json")
    for c in candidates:
        if c.is_file():
            return c
    return None


def fmt(value) -> str:
    if isinstance(value, float):
        return f"{value:.3f}"
    return str(value)


def build(data: dict) -> list[str]:
    lines = ["### Architecture report", ""]
    comps = data.get("num_components", len(data.get("components") or []))
    ents = data.get("num_entities")
    edges = data.get("num_edges")
    smells = data.get("smells") or []
    rows = [("Components", comps)]
    if ents is not None:
        rows.append(("Entities", ents))
    if edges is not None:
        rows.append(("Edges", edges))
    metrics = data.get("metrics") or {}
    for key, val in metrics.items():
        if "rci" in key.lower():
            rows.append(("RCI (cohesive interactions)", fmt(val)))
            break
    rows.append(("Architectural smells", len(smells)))
    lines += ["| Metric | Value |", "| :-- | --: |"]
    lines += [f"| {k} | {v} |" for k, v in rows]
    if smells:
        lines += ["", "Smells:"]
        for s in smells[:5]:
            if isinstance(s, dict):
                kind = s.get("smell_type") or s.get("type") or "smell"
                sev = s.get("severity")
                affected = s.get("affected_components") or s.get("components") or []
                if isinstance(affected, list):
                    affected = ", ".join(str(a.get("name", a)) if isinstance(a, dict) else str(a) for a in affected[:6])
                label = f"{kind}" + (f" ({sev})" if sev else "") + (f": {affected}" if affected else "")
            else:
                label = str(s)
            lines.append(f"- {label}")
        if len(smells) > 5:
            lines.append(f"- \u2026 and {len(smells) - 5} more")
    return lines


def main() -> int:
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if not summary:
        print("::warning::GITHUB_STEP_SUMMARY is not set; skipping architecture summary.")
        return 0
    lines: list[str] = []
    try:
        path = find_results()
        if path is not None:
            lines = build(json.loads(path.read_text()))
            lines.append("")
    except Exception as exc:  # report-only
        print(f"::warning::Could not render architecture summary: {exc}")
        lines = []
    lines.append(CREDIT)
    with open(summary, "a", encoding="utf-8") as fh:
        fh.write("\n".join(lines) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
