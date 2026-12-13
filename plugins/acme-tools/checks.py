"""Sample plugin checks for the acme-tools convention.

Reads one plugin context JSON object from stdin and writes one
result JSON object to stdout. The host owns discovery, scope,
severity, and verdict; this module only measures the project
convention it ships: every ``@tool(name="...")`` declaration under
``acme/tools/`` has a unique name, is registered in ``TOOLS``, and
is documented in ``docs/tools.md``.

Uniqueness is repository-wide, so declarations are collected from
the whole ``acme/tools/`` tree in the candidate repository (the
host-passed ``repo``), not only from the offered changed files:
a rename that collides with an unchanged sibling must still fire.
"""

import ast
import json
import re
import sys
from pathlib import Path

PLUGIN = "acme-tools"
RULE_DUPLICATE = "LOCAL-001"
RULE_NOT_REGISTERED = "LOCAL-002"
RULE_NOT_DOCUMENTED = "LOCAL-003"
RULES = (RULE_DUPLICATE, RULE_NOT_REGISTERED, RULE_NOT_DOCUMENTED)

TOOLS_DIR = "acme/tools"
REGISTRY_PATH = "acme/tools/__init__.py"
DOCS_PATH = "docs/tools.md"

# Offered paths each rule must cover when the host offers them.
# These mirror the rules' records; the manifest `applies` list is
# the union that makes the host offer the files at all.
RULE_PATTERNS = {
    RULE_DUPLICATE: ["acme/tools/**"],
    RULE_NOT_REGISTERED: ["acme/tools/**"],
    RULE_NOT_DOCUMENTED: ["acme/tools/**", "docs/tools.md"],
}

TOOL_RE = re.compile(r"""@tool\(\s*name\s*=\s*(["'])([^"']+)\1\s*\)""")
DOC_NAME_RE = re.compile(r"`([a-z][a-z0-9_]*)`")


def glob_match(pattern, path):
    """Case-sensitive segment glob: `*` stays inside one segment,
    a whole-segment `**` spans segments (a trailing `/**` still
    requires at least one segment below the prefix)."""
    pat = pattern.split("/")
    segs = path.split("/")

    def segment_matches(p, text):
        star = retry = -1
        pi = ti = 0
        while ti < len(text):
            if pi < len(p) and (p[pi] == "*" or p[pi] == text[ti]):
                if p[pi] == "*":
                    star, retry = pi, ti
                pi += 1
                ti += 1
            elif star >= 0:
                pi = star + 1
                retry += 1
                ti = retry
            else:
                return False
        return all(c == "*" for c in p[pi:])

    def match(pat_rest, segs_rest):
        if not pat_rest:
            return not segs_rest
        head, rest = pat_rest[0], pat_rest[1:]
        if head == "**":
            if not rest:
                return bool(segs_rest)
            return any(match(rest, segs_rest[i:]) for i in range(len(segs_rest) + 1))
        if not segs_rest:
            return False
        return segment_matches(head, segs_rest[0]) and match(rest, segs_rest[1:])

    return match(pat, segs)


def read_text(path):
    try:
        return path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return ""


def declarations(root):
    """Map tool name -> sorted [(repo-relative path, line), ...]."""
    found = {}
    tools_dir = root.joinpath(*TOOLS_DIR.split("/"))
    if not tools_dir.is_dir():
        return found
    paths = sorted(
        tools_dir.rglob("*.py"),
        key=lambda p: p.relative_to(root).as_posix(),
    )
    for path in paths:
        rel = path.relative_to(root).as_posix()
        for number, line in enumerate(read_text(path).splitlines(), 1):
            match = TOOL_RE.search(line)
            if match:
                found.setdefault(match.group(2), []).append((rel, number))
    return found


def registered_names(root):
    """Names registered in `TOOLS` in the package registry module."""
    registry = root.joinpath(*REGISTRY_PATH.split("/"))
    try:
        tree = ast.parse(read_text(registry))
    except SyntaxError:
        return set()
    names = set()
    for node in tree.body:
        if not isinstance(node, ast.Assign):
            continue
        if not any(isinstance(t, ast.Name) and t.id == "TOOLS" for t in node.targets):
            continue
        value = node.value
        items = []
        if isinstance(value, ast.Dict):
            items = value.keys
        elif isinstance(value, (ast.List, ast.Tuple, ast.Set)):
            items = value.elts
        for item in items:
            if isinstance(item, ast.Constant) and isinstance(item.value, str):
                names.add(item.value)
    return names


def documented_names(root):
    """Tool names documented as backticked tokens in the docs page."""
    docs = root.joinpath(*DOCS_PATH.split("/"))
    return set(DOC_NAME_RE.findall(read_text(docs)))


def locations(occurrences):
    return [
        {
            "role": "primary" if index == 0 else "sibling",
            "path": path,
            "span": [line, line],
        }
        for index, (path, line) in enumerate(occurrences)
    ]


def finding(rule, occurrences, message, observed, expected, action):
    return {
        "rule": f"local/{PLUGIN}/{rule}",
        "severity": "error",
        "locations": locations(occurrences),
        "message": message,
        "evidence": {"observed": observed, "expected": expected},
        "remediation": {"action": action, "verify": "aw-swe check --changed"},
    }


def where(occurrences):
    return ", ".join(f"{path}:{line}" for path, line in occurrences)


def check(ctx):
    root = Path(ctx.get("repo") or ".")
    offered = sorted((ctx.get("files") or {}).keys())
    declared = declarations(root)
    registered = registered_names(root)
    documented = documented_names(root)

    findings = []
    for name in sorted(declared):
        occurrences = declared[name]
        if len(occurrences) > 1:
            findings.append(
                finding(
                    RULE_DUPLICATE,
                    occurrences,
                    f"duplicate tool name '{name}'",
                    f"name '{name}' is declared {len(occurrences)} times: "
                    f"{where(occurrences)}",
                    f"tool name '{name}' is declared exactly once in the repository",
                    f"rename one declaration of '{name}' so the name is unique",
                )
            )
    for name in sorted(declared):
        occurrences = declared[name]
        if name not in registered:
            findings.append(
                finding(
                    RULE_NOT_REGISTERED,
                    occurrences,
                    f"tool '{name}' is not registered in TOOLS",
                    f"tool '{name}' is declared at {where(occurrences)} but is "
                    f"not registered in TOOLS in {REGISTRY_PATH}",
                    f"tool '{name}' is registered in TOOLS",
                    f"add '{name}' to TOOLS in {REGISTRY_PATH}",
                )
            )
    for name in sorted(declared):
        occurrences = declared[name]
        if name not in documented:
            findings.append(
                finding(
                    RULE_NOT_DOCUMENTED,
                    occurrences,
                    f"tool '{name}' is missing from {DOCS_PATH}",
                    f"tool '{name}' is declared at {where(occurrences)} but is "
                    f"not documented in {DOCS_PATH}",
                    f"tool '{name}' is documented in {DOCS_PATH}",
                    f"document '{name}' in {DOCS_PATH}",
                )
            )

    runs = []
    for rule in RULES:
        covered = [
            path
            for path in offered
            if any(glob_match(pattern, path) for pattern in RULE_PATTERNS[rule])
        ]
        runs.append(
            {
                "rule": f"local/{PLUGIN}/{rule}",
                "status": "completed",
                "reason": None,
                "covered": covered,
            }
        )
    return {"findings": findings, "runs": runs}


def main():
    ctx = json.load(sys.stdin)
    sys.stdout.write(json.dumps(check(ctx)) + "\n")


if __name__ == "__main__":
    main()
