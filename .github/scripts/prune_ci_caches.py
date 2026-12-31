"""Keep the newest cache of each kind and delete the rest: each CI job's builds, and staging's deploy build.

CI caches of a job that no longer exists go too. `production-rust-` and anything unknown never match. Only
caches saved on staging count.
"""

import json
import os
import re
import subprocess

PREFIXES = ("ci-deps-v2-", "staging-rust-v3-")
GROUP = re.compile(r"^(ci-deps-v2-(?:crates-checks|app-checks)(?=-xcode-)|staging-rust-v3-macOS(?=-))")
REF = "refs/heads/staging"


def api(*args):
    return subprocess.check_output(["gh", "api", *args], text=True)


def listed(repo, prefix):
    # --paginate prints one JSON document per page.
    text = api("--paginate", f"repos/{repo}/actions/caches?per_page=100&ref={REF}&key={prefix}")
    decoder, caches, at = json.JSONDecoder(), [], 0
    while at < len(text):
        page, at = decoder.raw_decode(text, at)
        caches += page["actions_caches"]
        while at < len(text) and text[at].isspace():
            at += 1
    return caches


def stale(caches):
    """The caches to delete (id, key), and the newest kept per group."""
    groups, delete, keep = {}, [], []
    for cache in caches:
        if cache.get("ref", REF) != REF:
            continue
        if match := GROUP.match(cache["key"]):
            groups.setdefault(match.group(1), []).append(cache)
        elif cache["key"].startswith("ci-deps-v2-"):
            delete.append(cache)
    for group in sorted(groups):
        newest, *older = sorted(groups[group], key=lambda c: c["created_at"], reverse=True)
        keep.append(newest)
        delete += older
    return delete, keep


def main():
    repo = os.environ["GITHUB_REPOSITORY"]
    delete, keep = stale([cache for prefix in PREFIXES for cache in listed(repo, prefix)])
    for cache in delete:
        api("-X", "DELETE", f"repos/{repo}/actions/caches/{cache['id']}")
    print("| Kept cache | MB (compressed, measured) |\n| --- | ---: |")
    for cache in keep:
        print(f"| `{cache['key'][:90]}` | {cache['size_in_bytes'] / 1e6:.0f} |")
    print(f"\nDeleted {len(delete)} older cache(s).")


if __name__ == "__main__":
    main()
