"""Draw.io duplicate-cell-id check for one protocol-1 plugin turn.

Reads one plugin context JSON object from stdin and writes one
result JSON object to stdout. The host owns discovery, scope,
severity, and verdict; this module measures exactly one
predicate over the offered ``.drawio`` files: within a single
diagram page, an ``mxCell`` id may appear at most once. The same
id on two different pages is ordinary draw.io structure (every
page carries the reserved layer cells) and is not a finding.

Scope is the host-offered set (``ctx["files"]``), which the
protected host builds from the changed paths matching the
manifest ``applies`` patterns. An unchanged diagram is never
read, so a pass over an offered, changed diagram is the only
green this predicate can produce; there is no repository-wide
scan to fall back on.

A file that cannot be judged is incomplete, never clean: the
run is reported ``skipped`` with the reason naming the file and
cause (unreadable or unparseable XML, a non-``mxfile`` root,
compressed or otherwise non-editable source, a page without an
editable graph model or graph root, or a cell without an id).
The host turns a skipped required run over offered paths into
verdict 2 while keeping valid findings from other rules.
"""

import json
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

PLUGIN = "drawio"
RULE = "DRAWIO-001"
NAMESPACED = f"local/{PLUGIN}/{RULE}"


def cell_id_lines(lines, cell_id):
    """1-based lines carrying ``id="<cell_id>"`` in the source."""
    needle = re.compile(r'\bid="' + re.escape(cell_id) + '"')
    return [number for number, line in enumerate(lines, 1) if needle.search(line)]


def page_duplicates(root_el):
    """Map duplicated cell id -> occurrence count for one page root.

    Adapted from the per-page cell scan of the draw.io skill
    validator named in this directory's README (provenance
    there): cells are direct ``mxCell`` children of the page
    ``root``, ids are collected per page, and a repeat inside
    the same page is the finding. Cross-page repeats never
    enter this map because the map is rebuilt for every page.
    """
    counts = {}
    for cell in root_el.findall("mxCell"):
        cell_id = cell.get("id")
        if cell_id:
            counts[cell_id] = counts.get(cell_id, 0) + 1
    return {cell_id: n for cell_id, n in counts.items() if n > 1}


def judge_file(root, rel):
    """Return (findings, incomplete_reason) for one offered file.

    Exactly one of the two is meaningful: a reason string when
    the file cannot be judged under the predicate, otherwise
    the (possibly empty) duplicate-id findings for the file.
    """
    path = root.joinpath(*rel.split("/"))
    try:
        raw = path.read_bytes()
    except OSError as exc:
        return [], f"{rel}: cannot read file ({exc.strerror or exc})"
    try:
        mxfile = ET.fromstring(raw)
    except ET.ParseError as exc:
        return [], f"{rel}: XML does not parse ({exc})"
    if mxfile.tag != "mxfile":
        return [], f"{rel}: unsupported format (root element is <{mxfile.tag}>, not <mxfile>)"
    if mxfile.get("compressed", "true").lower() != "false":
        return [], (
            f"{rel}: unsupported format (compressed draw.io source; "
            'the predicate requires editable source with compressed="false")'
        )
    diagrams = mxfile.findall("diagram")
    if not diagrams:
        return [], f"{rel}: unsupported format (no <diagram> pages)"
    try:
        lines = raw.decode("utf-8", errors="replace").splitlines()
    except Exception:  # pragma: no cover - decode with replace cannot fail
        lines = []

    findings = []
    for page_index, diagram in enumerate(diagrams, start=1):
        page_name = diagram.get("name") or f"page-{page_index}"
        graph = diagram.find("mxGraphModel")
        if graph is None:
            return [], (
                f"{rel}: page '{page_name}' has no editable mxGraphModel "
                "(compressed or otherwise non-editable source)"
            )
        root_el = graph.find("root")
        if root_el is None:
            return [], f"{rel}: page '{page_name}' has no graph root"
        for cell in root_el.findall("mxCell"):
            if not cell.get("id"):
                return [], f"{rel}: page '{page_name}' has a cell without an id"
        for cell_id, count in sorted(page_duplicates(root_el).items()):
            found_lines = cell_id_lines(lines, cell_id)
            spans = found_lines[:count] or [1]
            while len(spans) < 2:
                spans.append(spans[-1])
            locations = [
                {
                    "role": "primary" if index == 0 else "sibling",
                    "path": rel,
                    "span": [line, line],
                }
                for index, line in enumerate(spans[:count])
            ]
            findings.append(
                {
                    "rule": NAMESPACED,
                    "severity": "error",
                    "locations": locations,
                    "message": (
                        f"duplicate cell id '{cell_id}' on page "
                        f"'{page_name}' in {rel}"
                    ),
                    "evidence": {
                        "observed": (
                            f"cell id '{cell_id}' appears {count} times on "
                            f"page '{page_name}' of {rel}"
                        ),
                        "expected": (
                            f"cell id '{cell_id}' appears at most once "
                            f"within each page of {rel} (repeats across "
                            "different pages are allowed)"
                        ),
                    },
                    "remediation": {
                        "action": (
                            f"rename the duplicate cell id '{cell_id}' on "
                            f"page '{page_name}' so it is unique within "
                            "that page"
                        ),
                        "verify": "aw-swe check --changed",
                    },
                }
            )
    findings.sort(key=lambda item: item["message"])
    return findings, None


def check(ctx):
    root = Path(ctx.get("repo") or ".")
    offered = sorted(
        path for path in (ctx.get("files") or {}) if path.endswith(".drawio")
    )
    findings = []
    incomplete = []
    for rel in offered:
        file_findings, reason = judge_file(root, rel)
        if reason is not None:
            incomplete.append(reason)
        else:
            findings.extend(file_findings)
    if incomplete:
        # Never report a partial clean verdict over input this
        # predicate cannot judge: no findings ride along on a
        # skipped run, and the host records the incompleteness.
        return {
            "findings": [],
            "runs": [
                {
                    "rule": NAMESPACED,
                    "status": "skipped",
                    "reason": "incomplete required input: " + "; ".join(incomplete),
                    "covered": [],
                }
            ],
        }
    return {
        "findings": findings,
        "runs": [
            {
                "rule": NAMESPACED,
                "status": "completed",
                "reason": None,
                "covered": offered,
            }
        ],
    }


def main():
    ctx = json.load(sys.stdin)
    sys.stdout.write(json.dumps(check(ctx)) + "\n")


if __name__ == "__main__":
    main()
