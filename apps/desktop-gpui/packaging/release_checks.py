"""Release gates shared by the unsigned CI bundle and signed publishers."""

import hashlib
import json
import re
import subprocess
import sys
import urllib.parse
import urllib.request
from pathlib import Path

# Last release measured 51.3 MB. Allow 5% headroom and ratchet down as size work lands.
MAX_DMG_BYTES = 53_865_000


def check_size(dmg):
    size = dmg.stat().st_size
    print(f"DMG size {size:,} bytes (budget {MAX_DMG_BYTES:,})")
    if not dmg.is_file() or not 0 < size <= MAX_DMG_BYTES:
        raise ValueError("Missing, empty or oversized DMG")


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def digest(stream):
    result = hashlib.sha256()
    for chunk in iter(lambda: stream.read(1024 * 1024), b""):
        result.update(chunk)
    return result.digest()


def verify_download(url, local):
    with local.open("rb") as source:
        expected = digest(source)
    request = urllib.request.Request(url, headers={"User-Agent": "takeaway-release-check"})
    with urllib.request.build_opener(NoRedirect).open(request, timeout=60) as response:
        if response.status != 200 or digest(response) != expected:
            raise ValueError(f"Served {local.name} differs from the build")
    print(f"Verified {local.name}")


def verify_archives(directory, base, version, product):
    feed = json.loads((directory / "latest.json").read_bytes())
    if feed["version"] != version or not re.fullmatch(r"\d+\.\d+\.\d+", version):
        raise ValueError("Unexpected release version")
    if not base.startswith("https://"):
        raise ValueError("Downloads must use HTTPS")
    archives = {"darwin-aarch64": "gz", "darwin-aarch64-zst": "zst"}
    if feed["platforms"].keys() != archives.keys():
        raise ValueError("Unexpected update platforms")
    for key, suffix in archives.items():
        name = f"{product}.app.tar.{suffix}"
        url = f"{base.rstrip('/')}/releases/{version}/{name}"
        entry = feed["platforms"][key]
        if entry["url"] != url or not entry["signature"].strip():
            raise ValueError(f"Unexpected URL or missing signature for {key}")
        verify_download(url, directory / name)


def check_swift_pins(root, messages):
    """Compare the Swift packages this build used with the committed Package.resolved files."""

    def git(*args):
        return subprocess.run(["git", "-C", root, *args], check=True, capture_output=True, text=True).stdout

    # Cargo names the folder each build script used in this run, so a record left in a cached
    # build folder by an older build is never read.
    records = {}
    for line in messages.read_bytes().split(b"\n"):
        if not line.startswith(b"{"):
            continue  # a macro in a dependency can print a line of its own here
        message = json.loads(line)
        if message["reason"] == "build-script-executed" and message["package_id"].startswith("path+file://"):
            url = message["package_id"].removeprefix("path+file://").split("#")[0]
            crate = Path(urllib.parse.unquote(url)).resolve()
            records.setdefault(crate, []).extend(Path(message["out_dir"]).glob("swift-rs/*/workspace-state.json"))

    def name(state):
        return f"{state.get('version') or 'no version'} ({state['revision']})"

    files = git("ls-files", "*Package.resolved").splitlines()
    problems = [] if files else ["No Package.resolved files to check"]
    for file in files:
        print(file)
        pinned = {p["identity"].lower(): name(p["state"]) for p in json.loads(git("show", f"HEAD:{file}"))["pins"]}
        found = [record for folder in (root.resolve() / file).parents for record in records.get(folder, [])]
        if not found:
            problems.append(f"{file}: no record of the versions this build used")
        for record in found:
            used = {
                d["packageRef"]["identity"].lower(): name(d["state"].get("checkoutState") or {"revision": "not a pinned checkout"})
                for d in json.loads(record.read_bytes())["object"]["dependencies"]
            }
            for package in sorted(pinned | used):
                print(f"  {package} {used.get(package, 'not used')}")
                if pinned.get(package) != used.get(package):
                    problems.append(f"{file}: {package} is pinned to {pinned.get(package, 'nothing')}, "
                                    f"but the build used {used.get(package, 'nothing')}")
        if diff := git("diff", "HEAD", "--", file):
            print(diff)
            problems.append(f"{file}: the build changed this file")
    if problems:
        raise ValueError("Swift packages differ from the pinned ones:\n" + "\n".join(problems))


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["size", path]:
            check_size(Path(path))
        case ["archives", directory, base, version, product]:
            verify_archives(Path(directory), base, version, product)
        case ["feed", directory, base]:
            verify_download(base.rstrip("/") + "/latest.json", Path(directory) / "latest.json")
        case ["swift-pins", root, messages]:
            check_swift_pins(Path(root), Path(messages))
        case _:
            sys.exit("Expected size DMG, archives DIR BASE VERSION PRODUCT, feed DIR BASE or swift-pins ROOT MESSAGES")
