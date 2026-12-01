#!/usr/bin/env python3
"""Tests for `scripts/build_srpm.py`."""

from __future__ import annotations

import pathlib
import tempfile
import unittest

from build_srpm import (
    build_kind, git_vendor_config, inspect_vendor, license_expression, lockfile_git_sources,
    parse_license_summary, patch_manifest_for_vendoring, require_updater_switch, rpm_version, vendor_config,
)
from update_aur import PackagingError

GIT_SOURCE = "git+https://github.com/anomalyco/rune?rev=67d73a5f18390686c8e9b8b3a32b3414ebd66db0#67d73a5f18390686c8e9b8b3a32b3414ebd66db0"


class BuildSrpmTests(unittest.TestCase):
    def test_versions_build_kind_and_licenses(self):
        for rel, ver, kind in (
            ("1.2.1", "1.2.1", "stable"), ("v1.2.1", "1.2.1", "stable"),
            ("1.3.0-alpha.1", "1.3.0~alpha.1", "alpha"), ("1.3.0-beta.2", "1.3.0~beta.2", "beta"),
            ("v1.3.0-rc.10", "1.3.0~rc.10", "rc"),
        ):
            self.assertEqual((rpm_version(rel), build_kind(rel)), (ver, kind))
        for bad in ("1.3.0-nightly.20261101", "1.3.0-nightly.20261101.2", "1.3", "1.3.0-rc1"):
            with self.assertRaises(PackagingError):
                rpm_version(bad)
        summary = (
            "### BEGIN LICENSE SUMMARY ###\n"
            "# (Apache-2.0 OR MIT) AND Unicode-3.0\n# MIT\n# MIT OR Apache-2.0\n"
            "# (MIT AND BSD-3-Clause) OR Zlib\n###  END LICENSE SUMMARY  ###\n"
        )
        self.assertEqual(
            license_expression(parse_license_summary(summary)),
            "Apache-2.0 AND (Apache-2.0 OR MIT) AND ISC AND MIT AND ((MIT AND BSD-3-Clause) OR Zlib) AND OFL-1.1 AND Unicode-3.0",
        )
        self.assertIn(" AND Apache-2.0 WITH LLVM-exception AND ", license_expression(["Apache-2.0 WITH LLVM-exception"]))

    def test_updater_switch_required_for_packaging(self):
        sw = 'println!("cargo::rerun-if-env-changed=STRATA_UPDATER");'
        other = 'println!("cargo::rerun-if-env-changed=STRATA_BUILD_COMMIT");'
        for files, ok in (({"build.rs": sw}, True), ({"crates/strata-desktop/build.rs": sw}, True), ({"build.rs": other}, False), ({}, False)):
            with self.subTest(files=files), tempfile.TemporaryDirectory() as d:
                src = pathlib.Path(d)
                for p, body in files.items():
                    (src / p).parent.mkdir(parents=True, exist_ok=True)
                    (src / p).write_text(body)
                if ok:
                    require_updater_switch(src, "v1.2.1")
                else:
                    with self.assertRaises(PackagingError):
                        require_updater_switch(src, "v1.1.1")

    def test_inspect_vendor_and_git_vendoring(self):
        def add_crate(base, rel, name, ver, lib="", extra=None):
            c = base / rel
            (c / "src").mkdir(parents=True)
            (c / "Cargo.toml").write_text(f'[package]\nname = "{name}"\nversion = "{ver}"\n')
            (c / ".cargo-checksum.json").write_text("{}")
            (c / "src/lib.rs").write_text(lib)
            if extra:
                (c / extra).parent.mkdir(parents=True, exist_ok=True)
                (c / extra).write_text("source")

        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            v, g = root / "vendor", root / "vendor-git/0"
            add_crate(v, "unrar_sys", "unrar_sys", "0.5.8")
            add_crate(v, "windows-sys-0.52.0", "windows-sys", "0.52.0")
            add_crate(v, "unrar", "unrar", "0.5.8", lib="pub mod archive;")
            add_crate(v, "serde", "serde", "1.0.0", extra="src/de.rs")
            self.assertEqual(inspect_vendor(v), (["unrar_sys v0.5.8", "windows-sys v0.52.0"], ["unrar"]))
            add_crate(g, "accesskit_macos", "accesskit_macos", "0.27.2")
            add_crate(g, "rune", "rune", "0.0.1", extra="src/lib.rs")
            stubs, forbidden = inspect_vendor(v, {g: GIT_SOURCE})
            self.assertIn("accesskit_macos v0.27.2 (https://github.com/anomalyco/rune?rev=67d73a5f18390686c8e9b8b3a32b3414ebd66db0#67d73a5f)", stubs)
            self.assertEqual(forbidden, ["unrar"])

        lock = {"package": [
            {"name": "strata", "version": "1.2.1"},
            {"name": "tiny-skia-path", "version": "0.11.4", "source": "registry+https://github.com/rust-lang/crates.io-index", "checksum": "abc"},
            {"name": "tiny-skia-path", "version": "0.11.4", "source": GIT_SOURCE},
            {"name": "rune", "version": "0.0.1", "source": GIT_SOURCE},
        ]}
        sources, cols = lockfile_git_sources(lock)
        self.assertEqual(sources, {GIT_SOURCE: {("tiny-skia-path", "0.11.4"), ("rune", "0.0.1")}})
        self.assertEqual(cols, [("tiny-skia-path", "0.11.4", GIT_SOURCE, "abc")])
        self.assertEqual(git_vendor_config([]), "")
        cfg = git_vendor_config([GIT_SOURCE])
        for needle in ('replace-with = "vendored-git-0"', 'directory = "vendor-git/0"', "[source.crates-io]"):
            self.assertIn(needle, vendor_config(cfg))
        want = 'tiny-skia-path = { git = "https://github.com/anomalyco/rune", rev = "67d73a5f18390686c8e9b8b3a32b3414ebd66db0" }'
        patched = patch_manifest_for_vendoring('[patch.crates-io]\nwinit = { path = "x" }\n', cols)
        self.assertEqual(patched.count("[patch.crates-io]"), 1)
        self.assertIn(want, patched)
        self.assertIn(want, patch_manifest_for_vendoring('[package]\nname = "demo"\n', cols))


if __name__ == "__main__":
    unittest.main()
