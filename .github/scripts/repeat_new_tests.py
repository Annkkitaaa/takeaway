#!/usr/bin/env python3
"""Run the tests a pull request adds or changes many times, so one that only passes sometimes fails here, before it
can block everyone else.

    repeat_new_tests.py api                      changed vitest files, in a new random order each time
    repeat_new_tests.py rust <cargo test args>   changed Rust tests, in the binaries the step before has built

Cargo starts this file again as its runner for each test binary, with that package's own folder and environment.
"""

import json
import os
import re
import subprocess
import sys
import time
import tomllib
from pathlib import Path

RUNS = 20
# shortcut: a slow test gets fewer runs than RUNS, raise this if flaky tests still get through
SECONDS = 90
TEST = re.compile(r"\s*#\[(?:\w+::)*test\b")
FN = re.compile(r"(\s*)(?:pub(?:\([^)]*\))? )?(?:async )?fn (\w+)")


def tests_at(source: str, lines: set[int]) -> set[str]:
    """Names of the Rust tests that hold any of these lines, attributes included. rustfmt puts the closing brace of a
    function on its own line at the function's own indent."""
    text, found, start = source.split("\n"), set(), None
    row = 0
    while row < len(text):
        if start is None:
            start = row if TEST.match(text[row]) else None
        elif fn := FN.match(text[row]):
            while row < len(text) - 1 and text[row] != fn[1] + "}":
                row += 1
            if lines & set(range(start + 1, row + 2)):
                found.add(fn[2])
            start = None
        row += 1
    return found


def changed_lines(diff: str) -> dict[str, set[int]]:
    """The new side's line numbers per file, from a diff without context. A pure removal counts as the line before it."""
    changed, file = {}, None
    for line in diff.split("\n"):
        if line.startswith("+++ "):
            file = line[6:] if line.startswith("+++ b/") else None
        elif file and (hunk := re.match(r"@@ -\S+ \+(\d+)(?:,(\d+))? @@", line)):
            first, count = int(hunk[1]), int(hunk[2] or 1)
            changed.setdefault(file, set()).update(range(first, first + max(count, 1)))
    return changed


def diff(*paths: str) -> dict[str, set[int]]:
    # HEAD is GitHub's merge of the pull request, so its first parent is the branch it goes into.
    if subprocess.run(["git", "rev-parse", "-q", "--verify", "HEAD^1"], capture_output=True).returncode:
        subprocess.run(["git", "fetch", "-q", "--no-tags", "--depth=2", "origin", os.environ["GITHUB_SHA"]], check=True)
    command = ["git", "-c", "core.quotePath=false", "diff", "-U0", "--no-color", "--no-ext-diff", "HEAD^1", "HEAD", "--", *paths]
    return changed_lines(subprocess.check_output(command, text=True))


def repeat(command: list[str], what: str) -> int:
    started = time.monotonic()
    for run in range(1, RUNS + 1):
        done = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
        if done.returncode:
            print(done.stdout)
            print(f"::error::A new or changed test in {what} failed on run {run} of {RUNS}.")
            return 1
        if time.monotonic() - started > SECONDS:
            break
    print(f"{what}: passed {run} times in {time.monotonic() - started:.0f}s")
    return 0


def package_of(file: Path) -> str:
    return str(next(folder for folder in file.resolve().parents if (folder / "Cargo.toml").is_file()))


def rust(cargo_args: list[str]) -> int:
    # The app job starts in the app's own folder, and git names files from the root.
    root = Path(subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).strip())
    packages: dict[str, set[str]] = {}
    for file, lines in diff(":(top)*.rs").items():
        if (root / file).is_file() and (names := tests_at((root / file).read_text(), lines)):
            packages.setdefault(package_of(root / file), set()).update(names)
    if not packages:
        print("No new or changed Rust tests.")
        return 0
    runner = json.dumps([sys.executable, "-I", str(Path(__file__).resolve()), "runner"])
    env = {**os.environ, "NEW_TESTS": json.dumps({folder: sorted(names) for folder, names in packages.items()})}
    command = ["cargo", "test", "--config", f"target.'cfg(all())'.runner={runner}", *cargo_args, "--lib", "--bins", "--tests", "--no-fail-fast"]
    return subprocess.run(command, env=env).returncode


def runner(binary: str) -> int:
    folder = os.environ["CARGO_MANIFEST_DIR"]
    names = json.loads(os.environ["NEW_TESTS"]).get(folder)
    if not names:
        return 0
    manifest = tomllib.loads((Path(folder) / "Cargo.toml").read_text())
    own_main = {t.get("name") for kind in ("test", "bench") for t in manifest.get(kind, []) if t.get("harness") is False}
    name = Path(binary).stem.rsplit("-", 1)[0]
    if name in own_main:
        return 0
    listed = subprocess.check_output([binary, "--list", "--format", "terse"], text=True).splitlines()
    tests = [t.removesuffix(": test") for t in listed if t.endswith(": test") and t.removesuffix(": test").rsplit("::", 1)[-1] in names]
    return repeat([binary, "--exact", *tests], f"{name} ({', '.join(tests)})") if tests else 0


def api() -> int:
    files = [str(Path(f).relative_to("apps/takeaway-api")) for f in diff("apps/takeaway-api/*.test.ts") if Path(f).is_file()]
    if not files:
        print("No new or changed API tests.")
        return 0
    command = ["pnpm", "-F", "@takeaway/api", "exec", "vitest", "run", "--sequence.shuffle.tests", *files]
    return repeat(command, ", ".join(files))


if __name__ == "__main__":
    mode, rest = sys.argv[1], sys.argv[2:]
    sys.exit(api() if mode == "api" else runner(rest[0]) if mode == "runner" else rust(rest))
