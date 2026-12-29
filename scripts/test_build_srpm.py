#!/usr/bin/env python3
"""Tests for `scripts/build_srpm.py`."""

from __future__ import annotations

import pathlib
import shutil
import subprocess
import tempfile
import unittest

from build_srpm import (
    build_kind,
    git_vendor_config,
    inspect_vendor,
    license_expression,
    lockfile_git_sources,
    parse_license_summary,
    patch_manifest_for_vendoring,
    require_updater_switch,
    rpm_version,
    vendor_config,
)
from update_aur import PackagingError


class RpmVersionTests(unittest.TestCase):

    def test_release_tags_map_onto_rpm_versions(self):
        for release, expected in (
            ("1.2.1", "1.2.1"),
            ("v1.2.1", "1.2.1"),
            ("1.3.0-alpha.1", "1.3.0~alpha.1"),
            ("1.3.0-beta.2", "1.3.0~beta.2"),
            ("v1.3.0-rc.10", "1.3.0~rc.10"),
        ):
            with self.subTest(release=release):
                self.assertEqual(rpm_version(release), expected)

    def test_nightlies_and_malformed_tags_are_rejected(self):
        for release in ("1.3.0-nightly.20261101", "1.3.0-nightly.20261101.2", "1.3", "1.3.0-rc1"):
            with self.subTest(release=release), self.assertRaises(PackagingError):
                rpm_version(release)

    def test_the_build_kind_follows_the_prerelease_stage(self):
        for release, expected in (
            ("1.2.1", "stable"),
            ("1.3.0-alpha.1", "alpha"),
            ("1.3.0-beta.1", "beta"),
            ("1.3.0-rc.2", "rc"),
        ):
            with self.subTest(release=release):
                self.assertEqual(build_kind(release), expected)


class LicenseExpressionTests(unittest.TestCase):

    def test_a_cargo2rpm_summary_joins_the_bundled_asset_licenses(self):
        summary = (
            "### BEGIN LICENSE SUMMARY ###\n"
            "# (Apache-2.0 OR MIT) AND Unicode-3.0\n"
            "# Apache-2.0 OR MIT\n"
            "# MIT\n"
            "# MIT OR Apache-2.0\n"
            "# Unicode-3.0 AND (MIT OR Apache-2.0)\n"
            "# (MIT AND BSD-3-Clause) OR Zlib\n"
            "###  END LICENSE SUMMARY  ###\n"
        )
        self.assertEqual(
            license_expression(parse_license_summary(summary)),
            "Apache-2.0 AND (Apache-2.0 OR MIT) AND ISC AND MIT AND ((MIT AND BSD-3-Clause) OR Zlib)"
            " AND OFL-1.1 AND Unicode-3.0",
        )

    def test_an_exception_needs_no_parentheses(self):
        self.assertIn(
            " AND Apache-2.0 WITH LLVM-exception AND ",
            license_expression(["Apache-2.0 WITH LLVM-exception"]),
        )


class UpdaterSwitchTests(unittest.TestCase):

    def test_only_sources_that_can_compile_out_the_updater_are_packaged(self):
        switch = 'println!("cargo::rerun-if-env-changed=STRATA_UPDATER");'
        other = 'println!("cargo::rerun-if-env-changed=STRATA_BUILD_COMMIT");'
        for build_scripts, packaged in (
            ({"build.rs": switch}, True),
            ({"build.rs": other, "crates/strata-desktop/build.rs": switch}, True),
            ({"crates/strata-desktop/build.rs": switch}, True),
            ({"build.rs": other, "crates/strata-core/build.rs": other}, False),
            ({"crates/strata-core/build.rs": other}, False),
            ({}, False),
        ):
            with self.subTest(build_scripts=build_scripts), tempfile.TemporaryDirectory() as scratch:
                source = pathlib.Path(scratch)
                for path, contents in build_scripts.items():
                    (source / path).parent.mkdir(parents=True, exist_ok=True)
                    (source / path).write_text(contents)
                if packaged:
                    require_updater_switch(source, "v1.2.1")
                else:
                    with self.assertRaises(PackagingError):
                        require_updater_switch(source, "v1.1.1")


class InspectVendorTests(unittest.TestCase):

    def crate(self, vendor, directory, name, version, lib="", extra=None):
        crate = vendor / directory
        (crate / "src").mkdir(parents=True)
        (crate / "Cargo.toml").write_text(
            f'[dependencies.libc]\nversion = "0.2"\n\n[package]\nname = "{name}"\nversion = "{version}"\n'
        )
        (crate / ".cargo-checksum.json").write_text("{}")
        (crate / "src" / "lib.rs").write_text(lib)
        if extra:
            (crate / extra).parent.mkdir(parents=True, exist_ok=True)
            (crate / extra).write_text("source")

    def test_stubs_are_listed_and_forbidden_crates_must_be_stubs(self):
        with tempfile.TemporaryDirectory() as scratch:
            vendor = pathlib.Path(scratch)
            self.crate(vendor, "unrar_sys", "unrar_sys", "0.5.8")
            self.crate(vendor, "windows-sys-0.52.0", "windows-sys", "0.52.0")
            self.crate(vendor, "unrar", "unrar", "0.5.8", lib="pub mod archive;")
            self.crate(vendor, "serde", "serde", "1.0.0", extra="src/de.rs")
            self.assertEqual(
                inspect_vendor(vendor),
                (["unrar_sys v0.5.8", "windows-sys v0.52.0"], ["unrar"]),
            )

    def test_git_vendor_dirs_format_stubs_with_short_commit_and_reject_forbidden(self):
        git_source = (
            "git+https://github.com/anomalyco/rune"
            "?rev=67d73a5f18390686c8e9b8b3a32b3414ebd66db0"
            "#67d73a5f18390686c8e9b8b3a32b3414ebd66db0"
        )
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            vendor = root / "vendor"
            git_dir = root / "vendor-git" / "0"
            self.crate(vendor, "windows-sys", "windows-sys", "0.52.0")
            self.crate(git_dir, "accesskit_macos", "accesskit_macos", "0.27.2")
            self.crate(git_dir, "rune", "rune", "0.0.1", extra="src/lib.rs")
            self.assertEqual(
                inspect_vendor(vendor, {git_dir: git_source}),
                (
                    [
                        "accesskit_macos v0.27.2 "
                        "(https://github.com/anomalyco/rune?rev=67d73a5f18390686c8e9b8b3a32b3414ebd66db0#67d73a5f)",
                        "windows-sys v0.52.0",
                    ],
                    [],
                ),
            )


class GitVendorConfigTests(unittest.TestCase):

    GIT_SOURCE = (
        "git+https://github.com/anomalyco/rune"
        "?rev=67d73a5f18390686c8e9b8b3a32b3414ebd66db0"
        "#67d73a5f18390686c8e9b8b3a32b3414ebd66db0"
    )

    def test_lockfile_git_sources_finds_git_packages_and_registry_collisions(self):
        lockfile = {
            "package": [
                {"name": "strata", "version": "1.2.1"},
                {
                    "name": "tiny-skia-path",
                    "version": "0.11.4",
                    "source": "registry+https://github.com/rust-lang/crates.io-index",
                    "checksum": "abc123",
                },
                {
                    "name": "tiny-skia-path",
                    "version": "0.11.4",
                    "source": self.GIT_SOURCE,
                },
                {
                    "name": "rune",
                    "version": "0.0.1",
                    "source": self.GIT_SOURCE,
                },
            ]
        }
        git_sources, collisions = lockfile_git_sources(lockfile)
        self.assertEqual(
            git_sources,
            {self.GIT_SOURCE: {("tiny-skia-path", "0.11.4"), ("rune", "0.0.1")}},
        )
        self.assertEqual(
            collisions,
            [("tiny-skia-path", "0.11.4", self.GIT_SOURCE, "abc123")],
        )

    def test_git_vendor_config_replaces_each_git_source_with_its_own_directory(self):
        self.assertEqual(git_vendor_config([]), "")
        config = git_vendor_config([self.GIT_SOURCE])
        self.assertIn(
            '[source."git+https://github.com/anomalyco/rune?rev=67d73a5f18390686c8e9b8b3a32b3414ebd66db0"]',
            config,
        )
        self.assertIn('git = "https://github.com/anomalyco/rune"', config)
        self.assertIn('rev = "67d73a5f18390686c8e9b8b3a32b3414ebd66db0"', config)
        self.assertIn('replace-with = "vendored-git-0"', config)
        self.assertIn("[source.vendored-git-0]", config)
        self.assertIn('directory = "vendor-git/0"', config)
        combined = vendor_config(config)
        self.assertIn("[source.crates-io]", combined)
        self.assertIn("[source.vendored-git-0]", combined)

    def test_patch_manifest_for_vendoring_appends_to_or_creates_patch_table(self):
        collisions = [("tiny-skia-path", "0.11.4", self.GIT_SOURCE, "abc123")]
        expected = (
            'tiny-skia-path = { git = "https://github.com/anomalyco/rune", '
            'rev = "67d73a5f18390686c8e9b8b3a32b3414ebd66db0" }'
        )
        with_patch = patch_manifest_for_vendoring('[patch.crates-io]\nwinit = { path = "x" }\n', collisions)
        self.assertEqual(with_patch.count("[patch.crates-io]"), 1)
        self.assertIn(expected, with_patch)

        without_patch = patch_manifest_for_vendoring('[package]\nname = "demo"\n', collisions)
        self.assertIn("[patch.crates-io]", without_patch)
        self.assertIn(expected, without_patch)


class SpecPrepTests(unittest.TestCase):
    def test_rust_sources_lose_the_executable_bit_and_the_unrar_license_is_dropped(self):
        root = pathlib.Path(__file__).resolve().parent.parent
        spec = (root / "packaging/rpm/strata.spec.in").read_text()
        prep = spec.split("\n%prep\n", 1)[1].split("\n%build\n", 1)[0]
        prep = "\n".join(line for line in prep.splitlines() if not line.startswith("%"))
        with tempfile.TemporaryDirectory() as directory:
            work = pathlib.Path(directory)
            sources = [work / "vendor/a/src/lib.rs", work / "vendor-git/0/b/src/lib.rs"]
            script = work / "vendor/a/configure"
            licenses = work / "data/licenses"
            for path in (*sources, script, licenses / "UnRAR.txt", licenses / "Lucide-ISC.txt"):
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("#![no_std]\n")
                path.chmod(0o755)
            subprocess.run(
                ["bash", "-ec", prep], cwd=work, check=True, capture_output=True, text=True
            )
            self.assertEqual({path.stat().st_mode & 0o777 for path in sources}, {0o644})
            self.assertEqual(script.stat().st_mode & 0o777, 0o755)
            self.assertEqual([path.name for path in licenses.iterdir()], ["Lucide-ISC.txt"])


class SpecInstallTests(unittest.TestCase):
    def test_the_package_installs_and_owns_every_bundled_plugin(self):
        root = pathlib.Path(__file__).resolve().parent.parent
        spec = (root / "packaging/rpm/strata.spec.in").read_text()
        install = spec.split("\n%install\n", 1)[1].split("\n%check\n", 1)[0]
        owned = spec.split("\n%files\n", 1)[1].split("\n%changelog\n", 1)[0].splitlines()
        self.assertIn("%{_datadir}/strata/plugins/", owned)
        bundled = root / "data/plugins"
        shipped = {str(path.relative_to(bundled)) for path in bundled.rglob("*") if path.is_file()}
        for plugin in (path.name for path in bundled.iterdir() if path.is_dir()):
            self.assertIn(f"{plugin}/manifest.toml", shipped)
        with tempfile.TemporaryDirectory() as directory:
            work = pathlib.Path(directory)
            (work / "target/rpm").mkdir(parents=True)
            (work / "target/rpm/strata").write_text("")
            (work / "data").mkdir()
            for source in (root / "data").iterdir():
                if source.name != "plugins":
                    (work / "data" / source.name).symlink_to(source)
            shutil.copytree(bundled, work / "data/plugins")
            for path in [work / "data/plugins", *(work / "data/plugins").rglob("*")]:
                path.chmod(0o700 if path.is_dir() else 0o600)
            for macro, value in (
                ("%{buildroot}", str(work / "buildroot")),
                ("%{_bindir}", "/usr/bin"),
                ("%{_datadir}", "/usr/share"),
            ):
                install = install.replace(macro, value)
            self.assertNotIn("%{", install)
            subprocess.run(
                ["bash", "-ec", install], cwd=work, check=True, capture_output=True, text=True
            )
            installed = work / "buildroot/usr/share/strata/plugins"
            found = [installed, *installed.rglob("*")]
            self.assertEqual(
                {str(path.relative_to(installed)) for path in found if path.is_file()}, shipped
            )
            self.assertEqual(
                {(path.stat().st_mode & 0o777, path.is_dir()) for path in found},
                {(0o755, True), (0o644, False)},
            )


if __name__ == "__main__":
    unittest.main()
