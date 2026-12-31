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
import tempfile
import time
import tomllib
from pathlib import Path

RUNS = 20
# shortcut: a slow test gets fewer runs than RUNS, raise this if flaky tests still get through
SECONDS = 90
# For all test binaries of a job together, and the most a single run may take before it counts as hung.
TOTAL = 300
HUNG = 300
TEST = re.compile(r"\s*#\[(?:\w+::)*test\b")
FN = re.compile(r"\s*(?:pub(?:\([^)]*\))? )?(?:async )?fn (\w+)")


def tests_at(source: str, lines: set[int]) -> set[str]:
    """Names of the Rust tests that hold any of these lines. A test counts from its attribute to the next test's, so
    a helper in between repeats the test above it, which does no harm.
    shortcut: tests a macro writes have no `fn` here and aren't repeated, add their macro if one turns out flaky"""
    text = source.split("\n")
    starts = [row for row, line in enumerate(text) if TEST.match(line)]
    found = set()
    for start, end in zip(starts, [*starts[1:], len(text)]):
        name = next((fn[1] for line in text[start:end] if (fn := FN.match(line))), None)
        if name and lines & set(range(start + 1, end + 1)):
            found.add(name)
    return found


def module_of(file: Path, package: Path) -> str:
    """The module path a file's tests start with: src/a/b.rs is a::b, and a crate's root file has none."""
    parts = list(file.relative_to(package).with_suffix("").parts[1:])
    if parts and (parts[-1] == "mod" or parts in (["lib"], ["main"])):
        parts.pop()
    return "".join(part + "::" for part in parts) if file.is_relative_to(package / "src") else ""


def pick(tests: list[str], wanted: list[list[str]]) -> list[str]:
    """The listed tests that were changed. Another module may hold a test of the same name, so the file's module
    decides, unless no test sits there (a #[path] module)."""
    picked = set()
    for module, name in wanted:
        named = [test for test in tests if test.rsplit("::", 1)[-1] == name]
        picked.update([test for test in named if test.startswith(module)] or named)
    return sorted(picked)


def changed_lines(diff: str) -> dict[str, set[int]]:
    """The new side's line numbers per file, from a diff without context. A pure removal counts as the line before it."""
    changed, file = {}, None
    for line in diff.split("\n"):
        if line.startswith("+++ "):
            file = line[6:].rstrip("\t") if line.startswith("+++ b/") else None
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
        try:
            done = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace", timeout=HUNG)
        except subprocess.TimeoutExpired:
            print(f"::error::A new or changed test in {what} hung on run {run} of {RUNS}.")
            return 1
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
    packages: dict[str, list[tuple[str, str]]] = {}
    for file, lines in diff(":(top)*.rs").items():
        if (root / file).is_file() and (names := tests_at((root / file).read_text(), lines)):
            package = package_of(root / file)
            module = module_of((root / file).resolve(), Path(package))
            packages.setdefault(package, []).extend((module, name) for name in sorted(names))
    if not packages:
        print("No new or changed Rust tests.")
        return 0
    runner = json.dumps([sys.executable, "-I", str(Path(__file__).resolve()), "runner"])
    command = ["cargo", "test", "--config", f"target.'cfg(all())'.runner={runner}", *cargo_args, "--lib", "--bins", "--tests", "--no-fail-fast"]
    # A file, because a big pull request's names can be longer than Linux lets one variable be.
    with tempfile.NamedTemporaryFile("w", suffix=".json") as wanted:
        json.dump(packages, wanted)
        wanted.flush()
        env = {**os.environ, "NEW_TESTS": wanted.name, "NEW_TESTS_UNTIL": str(time.time() + TOTAL)}
        return subprocess.run(command, env=env).returncode


def runner(binary: str) -> int:
    folder = os.environ["CARGO_MANIFEST_DIR"]
    wanted = json.loads(Path(os.environ["NEW_TESTS"]).read_text()).get(folder)
    if not wanted:
        return 0
    manifest = tomllib.loads((Path(folder) / "Cargo.toml").read_text())
    own_main = {t.get("name", "").replace("-", "_") for kind in ("test", "bench") for t in manifest.get(kind, []) if t.get("harness") is False}
    name = Path(binary).stem.rsplit("-", 1)[0]
    if name in own_main:
        return 0

    def listed(*only: str) -> set[str]:
        lines = subprocess.check_output([binary, "--list", "--format", "terse", *only], text=True).splitlines()
        return {line.removesuffix(": test") for line in lines if line.endswith(": test")}

    tests = pick(sorted(listed() - listed("--ignored")), wanted)
    if tests and time.time() > float(os.environ["NEW_TESTS_UNTIL"]):
        print(f"{name}: not repeated, the time for repeats is used up")
        return 0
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
