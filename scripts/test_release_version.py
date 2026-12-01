#!/usr/bin/env python3
"""Tests for `scripts/release_version.py`."""

from __future__ import annotations

import unittest

from release_version import (
    VersionError, compute_next_version, ensure_tag_available, next_prerelease_ordinal, nightly_version, split_tags,
)


class ReleaseVersionTests(unittest.TestCase):
    def test_stable_prerelease_and_nightly_version_computation(self) -> None:
        tags = ["v0.5.1-alpha.2", "v0.5.1-beta.3", "v0.5.1-rc.4"]
        for cur, bump, mode, existing, date, want in (
            ("0.5.0", "patch", "stable", ["v0.4.0", "v0.5.0", "v0.5.0-rc.1"], None, "0.5.1"),
            ("0.5.7", "minor", "stable", [], None, "0.6.0"),
            ("0.5.7", "major", "stable", [], None, "1.0.0"),
            ("0.5.0", "patch", "alpha", tags, None, "0.5.1-alpha.3"),
            ("0.5.0", "patch", "beta", tags, None, "0.5.1-beta.4"),
            ("0.5.0", "patch", "rc", tags, None, "0.5.1-rc.5"),
            ("0.5.0", "patch", "rc", ["v0.5.0", "v0.4.0-rc.3", "v0.5.1-nightly.20260101"], None, "0.5.1-rc.1"),
            ("0.5.0", "patch", "rc", [f"v0.5.1-rc.{n}" for n in range(1, 11)], None, "0.5.1-rc.11"),
            ("0.7.0", "minor", "nightly", [], "20260904", "0.8.0-nightly.20260904"),
            ("0.7.0", "minor", "nightly", ["v0.8.0-nightly.20260904", "v0.8.0-nightly.20260904.1"], "20260904", "0.8.0-nightly.20260904.2"),
        ):
            with self.subTest(cur=cur, bump=bump, mode=mode):
                self.assertEqual(compute_next_version(cur, bump, mode, existing, date), want)
        # Numeric ordering regardless of insertion order; non-numeric suffixes ignored.
        self.assertEqual(next_prerelease_ordinal("0.5.1", "rc", ["v0.5.1-rc.10", "v0.5.1-rc.9"]), 11)
        self.assertEqual(next_prerelease_ordinal("0.5.1", "rc", ["v0.5.1-rc.abc", "v0.5.1-rc.", "v0.5.2-rc.9"]), 1)
        self.assertEqual(nightly_version("0.8.0", "20260904", ["v0.8.0-nightly.20260903.9", "v0.9.0-nightly.20260904.9"]), "0.8.0-nightly.20260904")
        self.assertEqual(split_tags("v0.5.0\nv0.5.1-rc.1\n\nv0.4.0"), ["v0.5.0", "v0.5.1-rc.1", "v0.4.0"])
        self.assertEqual(split_tags("   \n  "), [])

    def test_collisions_and_invalid_inputs_are_rejected(self) -> None:
        ensure_tag_available("v0.5.1-rc.3", ["v0.5.1-rc.1", "v0.5.1-rc.2"])
        with self.assertRaisesRegex(VersionError, "already exists"):
            ensure_tag_available("v0.5.1-rc.3", ["v0.5.1-rc.3"])
        with self.assertRaisesRegex(VersionError, "already exists"):
            compute_next_version("0.5.0", "patch", "stable", ["v0.5.1"])
        for cur, bump, mode, date in (
            ("0.5.0-rc.1", "patch", "stable", None),
            ("0.5.0", "sideways", "stable", None),
            ("0.5.0", "patch", "canary", None),
            ("0.7.0", "minor", "nightly", None),
            ("0.7.0", "minor", "nightly", ""),
            ("0.7.0", "minor", "nightly", "20261301"),
            ("0.7.0", "minor", "nightly", "20260230"),
            ("0.7.0", "minor", "nightly", "2026-09-04"),
        ):
            with self.subTest(cur=cur, bump=bump, mode=mode, date=date), self.assertRaises(VersionError):
                compute_next_version(cur, bump, mode, [], date)
        with self.assertRaises(VersionError):
            next_prerelease_ordinal("0.5.1", "preview", [])


if __name__ == "__main__":
    unittest.main()
