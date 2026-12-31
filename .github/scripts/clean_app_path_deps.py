#!/usr/bin/env python3
"""Remove every repo-owned package from the target dir before the CI dependency cache is saved.

Our crates change on every commit, so their build output would only grow the cache. Third-party
dependencies stay.
"""

import json
import subprocess
import sys
from pathlib import Path


def own_package_names(metadata: dict, repo: Path) -> list[str]:
    """Names of the repo-owned packages. Cargo ignores a package id here and cleans by name, so a name shared with
    a dependency would also clean that dependency; refuse instead (the caller skips the cache save)."""
    ours, others = [], []
    for package in metadata["packages"]:
        (ours if Path(package["manifest_path"]).resolve().is_relative_to(repo) else others).append(package)
    own = {p["name"] for p in ours}
    # Cleaning removes files by target name too: a test called image took the image library and all that uses it.
    shared = sorted((own | target_names(ours)) & ({p["name"] for p in others} | target_names(others, {"lib", "rlib", "dylib", "cdylib", "staticlib", "proc-macro"})))
    if shared:
        raise SystemExit("Repo crates or their tests share a name with a dependency: " + ", ".join(shared))
    return sorted(own)


def target_names(packages: list[dict], kinds: set[str] = frozenset({"lib", "bin", "test", "bench"})) -> set[str]:
    """Of a dependency only the library is ever built here, so its own tests can't clash."""
    return {t["name"].replace("-", "_") for p in packages for t in p["targets"] if kinds & set(t["kind"])}


def clean_command(manifest: Path, ids: list[str], dry_run: bool = False) -> list[str]:
    """Cargo takes one package per -p, so the flag is repeated for each."""
    command = ["cargo", "clean", "--manifest-path", str(manifest)]
    if dry_run:
        command.append("--dry-run")
    for package in ids:
        command += ["-p", package]
    return command


def main() -> int:
    manifest = Path(sys.argv[1]).resolve()
    dry_run = "--dry-run" in sys.argv[2:]
    workspace = manifest.parent
    repo = next(
        (parent for parent in (workspace, *workspace.parents) if (parent / ".git").exists()),
        workspace,
    )
    metadata = json.loads(
        subprocess.check_output(
            [
                "cargo",
                "metadata",
                "--locked",
                "--format-version",
                "1",
                # Only this runner's platform: the others' crates are never built, so never downloaded here.
                "--filter-platform",
                "aarch64-apple-darwin",
                "--manifest-path",
                str(manifest),
            ],
            text=True,
        )
    )
    own = own_package_names(metadata, repo)
    if not own:
        print(f"No repo-owned packages in {workspace}")
        return 0
    subprocess.run(clean_command(manifest, own, dry_run), check=True)
    print(f"{'Would clean' if dry_run else 'Cleaned'} {len(own)} repo-owned packages from {workspace / 'target'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
