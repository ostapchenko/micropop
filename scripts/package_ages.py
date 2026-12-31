"""Fail if Cargo.lock holds a version that is too new, withdrawn or not from crates.io.

Usage: python3 -I scripts/package_ages.py [CUTOFF as YYYY-MM-DD]
A version passes only if it was published at or before the cutoff,
which defaults to 14 days ago.
"""

import concurrent.futures
import datetime
import http.client
import json
import pathlib
import sys
import time
import tomllib
import urllib.error
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
INDEX = "https://index.crates.io/"
MINIMUM_AGE = datetime.timedelta(days=14)
ATTEMPTS = 4
WORKERS = 8


class IndexUnavailable(Exception):
    """The crates.io index could not be read, so nothing can be judged."""


def index_path(name):
    name = name.lower()
    if len(name) <= 2:
        return f"{len(name)}/{name}"
    if len(name) == 3:
        return f"3/{name[0]}/{name}"
    return f"{name[:2]}/{name[2:4]}/{name}"


def fetch(name):
    """Every release of a crate; empty if crates.io has no such crate."""
    request = urllib.request.Request(
        INDEX + index_path(name), headers={"User-Agent": "package-check"}
    )
    for attempt in range(1, ATTEMPTS + 1):
        try:
            with urllib.request.urlopen(request, timeout=20) as response:
                return [json.loads(line) for line in response.read().splitlines()]
        except (OSError, http.client.HTTPException, ValueError) as error:
            if isinstance(error, urllib.error.HTTPError) and error.code == 404:
                return []
            if attempt == ATTEMPTS:
                raise IndexUnavailable(f"{name}: {error}") from error
            time.sleep(attempt)


def problem(package, releases, cutoff):
    """Why a crates.io package may not be used, or None."""
    release = next((r for r in releases if r["vers"] == package["version"]), None)
    if release is None:
        return "not on crates.io"
    if release["yanked"]:
        return "withdrawn"
    if "pubtime" not in release:
        return "publish time unknown"
    published = datetime.datetime.fromisoformat(release["pubtime"])
    if published > cutoff:
        return f"published {published:%Y-%m-%d}, too recent"
    return None


def check(packages, app, fetch_releases, cutoff):
    """One line for each locked package that breaks a rule."""
    dependencies = [p for p in packages if "source" in p or p["name"] != app]
    names = sorted({p["name"] for p in dependencies if p.get("source") == CRATES_IO})
    with concurrent.futures.ThreadPoolExecutor(WORKERS) as pool:
        releases = dict(zip(names, pool.map(fetch_releases, names)))

    found = []
    for package in dependencies:
        if package.get("source") == CRATES_IO:
            reason = problem(package, releases[package["name"]], cutoff)
        else:
            reason = "not from crates.io"
        if reason:
            found.append(f"{package['name']}@{package['version']}: {reason}")
    return found


def cutoff_from(arguments, now):
    if not arguments:
        return now - MINIMUM_AGE
    day = datetime.date.fromisoformat(arguments[0])
    return datetime.datetime.combine(day, datetime.time(), datetime.timezone.utc)


def read_toml(name):
    with open(ROOT / name, "rb") as file:
        return tomllib.load(file)


def main(arguments):
    cutoff = cutoff_from(arguments, datetime.datetime.now(datetime.timezone.utc))
    packages = read_toml("Cargo.lock")["package"]
    app = read_toml("Cargo.toml")["package"]["name"]
    try:
        found = check(packages, app, fetch, cutoff)
    except IndexUnavailable as error:
        print(f"could not read the crates.io index: {error}", file=sys.stderr)
        return 1

    for line in found:
        print(line, file=sys.stderr)
    if found:
        print(f"{len(found)} package versions failed the check", file=sys.stderr)
        return 1
    print(f"{len(packages) - 1} package versions passed the age and source check")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
