#!/usr/bin/env python3
"""Trusted in-process pytest collection over staged text files.

This launcher is written by the host adapter into a host-owned
staging directory and run with the runner-provided interpreter.
It exposes exactly two modes:

``--probe``
    Print the imported pytest version and nothing else.

``--collect <data_dir> <ini_path> <outfile> <file...>``
    Collect doctest items from the given staged ``.txt`` files with
    real pytest collection hooks and write the observed node IDs to
    ``outfile`` as a line payload. Test bodies never run: collection
    is captured at the runtest-loop hook, which this launcher
    replaces with a recorder that returns immediately.

The launcher never imports candidate code. The data directory is
walked before collection and must contain only regular ``.txt``
files: any other file, including ``conftest.py`` or a stray Python
module, aborts the run before pytest starts. Entry-point plugin
autoload is disabled before pytest is imported, and the host
starts this process with a scrubbed environment, so no plugin,
``conftest``, or environment setting from the checked tree can
influence the count.
"""

import os
import sys

# Plugin autoload must be off before pytest initializes its plugin
# manager; setting it here, ahead of the import, keeps every
# installed entry-point plugin out of the run.
os.environ["PYTEST_DISABLE_PLUGIN_AUTOLOAD"] = "1"

# The directory holding this launcher must not shadow installed
# packages (the host writes the launcher into staging, and staging
# is not a trusted import root).
_LAUNCHER_DIR = os.path.dirname(os.path.abspath(__file__))
sys.path = [
    entry
    for entry in sys.path
    if os.path.abspath(entry or os.getcwd()) != _LAUNCHER_DIR
]

import pytest  # noqa: E402

PAYLOAD_MAGIC = "aw-swe-pytest-collection-v1"


class _Capture:
    """Records collected node IDs at the runtest-loop hook.

    Returning True supplies the hook result, so pytest's own
    runtest loop never executes: no test body, doctest example, or
    fixture setup runs during collection.
    """

    def __init__(self) -> None:
        self.node_ids: list[str] = []

    def pytest_runtestloop(self, session: pytest.Session) -> bool:
        self.node_ids = [item.nodeid for item in session.items]
        return True


def _check_data_dir(data_dir: str) -> None:
    """Require every entry under ``data_dir`` to be a .txt file."""
    for root, dirnames, filenames in os.walk(data_dir):
        for dirname in dirnames:
            entry = os.path.join(root, dirname)
            if os.path.islink(entry):
                raise ValueError(f"symlink in staged data: {entry}")
        for filename in filenames:
            entry = os.path.join(root, filename)
            if os.path.islink(entry) or not filename.lower().endswith(".txt"):
                raise ValueError(f"non-text entry in staged data: {entry}")


def _probe() -> int:
    print(pytest.__version__)
    return 0


def _collect(argv: list[str]) -> int:
    if len(argv) < 3:
        raise ValueError("collect mode needs <data_dir> <ini> <outfile> [files...]")
    data_dir, ini_path, outfile = argv[0], argv[1], argv[2]
    files = argv[3:]
    _check_data_dir(data_dir)
    data_root = os.path.abspath(data_dir)
    for path in files:
        absolute = os.path.abspath(path)
        if os.path.commonpath([data_root, absolute]) != data_root:
            raise ValueError(f"collection file outside staged data: {path}")
        if not path.lower().endswith(".txt"):
            raise ValueError(f"collection file is not text: {path}")

    capture = _Capture()
    args = [
        "-c",
        ini_path,
        f"--rootdir={data_dir}",
        f"--confcutdir={data_dir}",
        "--doctest-glob=*.txt",
        "-p",
        "no:cacheprovider",
        *files,
    ]
    exit_code = int(pytest.main(args, plugins=[capture]))

    lines = [
        PAYLOAD_MAGIC,
        f"pytest_version {pytest.__version__}",
        f"count {len(capture.node_ids)}",
        *(f"node {node_id}" for node_id in capture.node_ids),
        f"pytest_exit {exit_code}",
    ]
    with open(outfile, "w", encoding="utf-8", newline="\n") as handle:
        handle.write("\n".join(lines) + "\n")
    return 0


def main(argv: list[str]) -> int:
    if not argv:
        raise ValueError("mode is required: --probe or --collect")
    if argv[0] == "--probe":
        if len(argv) != 1:
            raise ValueError("--probe takes no further arguments")
        return _probe()
    if argv[0] == "--collect":
        return _collect(argv[1:])
    raise ValueError(f"unknown mode: {argv[0]}")


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except Exception as error:  # noqa: BLE001 - report on stderr, exit nonzero
        print(f"pytest collection launcher failed: {error}", file=sys.stderr)
        sys.exit(3)
