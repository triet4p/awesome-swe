"""Frozen protocol template, kept unchanged for replay.

This is the minimal protocol-1 plugin exactly as shipped: it
reads the context object from stdin, ignores fields it does not
know, and answers with no findings plus a completed run covering
every offered file. Replay runs this checked-in copy against the
current host instead of regenerating a template at test time, so
a breaking wire change shows up here first. Do not edit; add a
new template directory for a new protocol major.
"""

import json
import sys

RULE = "local/template-v1/TEMPLATE-001"


def main():
    ctx = json.load(sys.stdin)
    covered = sorted((ctx.get("files") or {}).keys())
    result = {
        "findings": [],
        "runs": [
            {"rule": RULE, "status": "completed", "reason": None, "covered": covered}
        ],
    }
    sys.stdout.write(json.dumps(result) + "\n")


if __name__ == "__main__":
    main()
