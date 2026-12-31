"""Tests for package_ages.py. Run: python3 -I scripts/test_package_ages.py"""

import contextlib
import datetime
import importlib.util
import io
import json
import pathlib
import sys
import unittest
import urllib.error
from unittest import mock

# Loading the script must not leave a __pycache__ in the repository.
sys.dont_write_bytecode = True
SCRIPT = pathlib.Path(__file__).with_name("package_ages.py")
spec = importlib.util.spec_from_file_location("package_ages", SCRIPT)
package_ages = importlib.util.module_from_spec(spec)
spec.loader.exec_module(package_ages)

CUTOFF = datetime.datetime(2026, 6, 15, tzinfo=datetime.timezone.utc)
ROOT = {"name": "app", "version": "0.1.0"}


def locked(name="dep", version="1.0.0", source=package_ages.CRATES_IO):
    return {"name": name, "version": version, "source": source}


def release(vers="1.0.0", pubtime="2026-01-01T00:00:00Z", yanked=False):
    return {"vers": vers, "pubtime": pubtime, "yanked": yanked}


def problems(packages, releases):
    return package_ages.check(packages, "app", lambda name: releases, CUTOFF)


class Check(unittest.TestCase):
    def test_old_version_from_crates_io_passes(self):
        self.assertEqual(problems([ROOT, locked()], [release()]), [])

    def test_version_published_after_the_cutoff_is_listed(self):
        found = problems([locked()], [release(pubtime="2026-06-15T00:00:01Z")])
        self.assertEqual(found, ["dep@1.0.0: published 2026-06-15, too recent"])

    def test_withdrawn_version_is_listed(self):
        found = problems([locked()], [release(yanked=True)])
        self.assertEqual(found, ["dep@1.0.0: withdrawn"])

    def test_version_missing_from_the_index_is_listed(self):
        found = problems([locked()], [release(vers="0.9.0")])
        self.assertEqual(found, ["dep@1.0.0: not on crates.io"])

    def test_version_without_a_publish_time_is_listed(self):
        found = problems([locked()], [{"vers": "1.0.0", "yanked": False}])
        self.assertEqual(found, ["dep@1.0.0: publish time unknown"])

    def test_git_package_is_listed(self):
        found = problems([locked(source="git+https://example.invalid/dep")], [release()])
        self.assertEqual(found, ["dep@1.0.0: not from crates.io"])

    def test_local_path_package_other_than_the_app_is_listed(self):
        found = problems([ROOT, {"name": "local", "version": "1.0.0"}], [release()])
        self.assertEqual(found, ["local@1.0.0: not from crates.io"])


class Paths(unittest.TestCase):
    def test_index_paths_follow_the_sparse_index_layout(self):
        paths = [package_ages.index_path(name) for name in ["a", "ab", "Abc", "serde"]]
        self.assertEqual(paths, ["1/a", "2/ab", "3/a/abc", "se/rd/serde"])


class Fetch(unittest.TestCase):
    def response(self, *entries):
        return io.BytesIO("".join(json.dumps(e) + "\n" for e in entries).encode())

    def test_transient_failure_is_retried(self):
        answers = [urllib.error.URLError("dns"), self.response(release())]
        with mock.patch("urllib.request.urlopen", side_effect=answers), mock.patch("time.sleep"):
            self.assertEqual(package_ages.fetch("dep"), [release()])

    def test_lasting_failure_is_raised(self):
        failure = urllib.error.URLError("dns")
        with mock.patch("urllib.request.urlopen", side_effect=failure), mock.patch("time.sleep"):
            with self.assertRaises(package_ages.IndexUnavailable):
                package_ages.fetch("dep")


class Main(unittest.TestCase):
    def test_network_failure_exits_with_one(self):
        errors = io.StringIO()
        failure = urllib.error.URLError("dns")
        with mock.patch("urllib.request.urlopen", side_effect=failure), mock.patch("time.sleep"):
            with contextlib.redirect_stderr(errors):
                self.assertEqual(package_ages.main([]), 1)
        self.assertIn("could not read the crates.io index", errors.getvalue())

    def test_default_cutoff_is_fourteen_days_ago(self):
        now = datetime.datetime(2026, 12, 30, 12, tzinfo=datetime.timezone.utc)
        expected = datetime.datetime(2026, 12, 16, 12, tzinfo=datetime.timezone.utc)
        self.assertEqual(package_ages.cutoff_from([], now), expected)

    def test_cutoff_argument_replaces_the_default(self):
        expected = datetime.datetime(2020, 1, 1, tzinfo=datetime.timezone.utc)
        self.assertEqual(package_ages.cutoff_from(["2020-01-01"], CUTOFF), expected)


if __name__ == "__main__":
    unittest.main()
