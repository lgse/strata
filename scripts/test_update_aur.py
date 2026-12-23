#!/usr/bin/env python3
"""Tests for `scripts/update_aur.py`."""

from __future__ import annotations

import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

from update_aur import (
    PACKAGES,
    PackagingError,
    archive_name,
    package_values,
    package_version,
    parse_checksum,
    preview_release_version,
    release_version,
    render,
    stable_release_version,
)

DIGEST = "0" * 64
OTHER_DIGEST = "1" * 64
LAST_GTK4_RELEASE = (1, 2, 2)
GTK4_REQUIRED_DEPENDS = {
    "gstreamer>=1.20",
    "gst-plugins-base",
    "gtk4>=4.12",
    "gtksourceview5",
}
GTK4_OPTIONAL_DEPENDS = {
    "gst-libav: additional media format playback",
    "gst-plugins-good: media playback in previews",
}


def pkgbuild_field(contents: str, name: str) -> str:
    match = re.search(rf"^{re.escape(name)}=(.+)$", contents, re.MULTILINE)
    if match is None:
        raise AssertionError(f"missing {name}= in PKGBUILD")
    return match.group(1).strip()


def pkgbuild_array(contents: str, name: str) -> list[str]:
    match = re.search(
        rf"^{re.escape(name)}=\((?:([^\n]+)|\n(.*?)\n)\)$",
        contents,
        re.MULTILINE | re.DOTALL,
    )
    if match is None:
        raise AssertionError(f"missing {name}=(...) in PKGBUILD")
    body = match.group(1) if match.group(1) is not None else match.group(2)
    return re.findall(r"'([^']+)'", body)


def srcinfo_values(contents: str, name: str) -> list[str]:
    return re.findall(rf"^\t{re.escape(name)} = (.+)$", contents, re.MULTILINE)


def core_version_tuple(version: str) -> tuple[int, int, int]:
    core = release_version(version).split("-", 1)[0]
    major, minor, patch = (int(part) for part in core.split("."))
    return (major, minor, patch)


class PackageVersionTests(unittest.TestCase):

    def test_a_stable_version_is_unchanged(self):
        self.assertEqual(package_version("0.7.0"), "0.7.0")

    def test_a_leading_v_is_dropped(self):
        self.assertEqual(package_version("v0.7.0"), "0.7.0")

    def test_only_the_prerelease_hyphen_is_removed(self):
        self.assertEqual(package_version("0.8.0-rc.1"), "0.8.0rc.1")
        self.assertEqual(package_version("0.8.0-beta.2"), "0.8.0beta.2")
        self.assertEqual(package_version("0.8.0-alpha.10"), "0.8.0alpha.10")

    def test_a_nightly_keeps_its_date_and_disambiguator_separate(self):
        self.assertEqual(
            package_version("0.8.0-nightly.20260901"), "0.8.0nightly.20260901"
        )
        self.assertEqual(
            package_version("0.8.0-nightly.20260901.2"), "0.8.0nightly.20260901.2"
        )

    def test_the_result_never_contains_a_character_pkgver_forbids(self):
        for version in (
            "0.7.0",
            "0.8.0-rc.1",
            "0.8.0-alpha.10",
            "0.8.0-nightly.20260901.2",
        ):
            mangled = package_version(version)
            self.assertFalse(
                set(mangled) & set(":/- \t"),
                f"{mangled!r} contains a character pkgver forbids",
            )

    def test_the_result_never_contains_a_hyphen(self):
        for version in ("0.8.0-rc.1", "0.8.0-nightly.20260901.2"):
            self.assertNotIn("-", package_version(version))

    def test_a_malformed_version_is_rejected(self):
        for version in (
            "0.8",
            "0.8.0.1",
            "latest",
            "0.8.0-rc 1",
            "0.8.0-preview.1",
            "",
        ):
            with self.assertRaises(PackagingError):
                package_version(version)


class ChecksumTests(unittest.TestCase):
    def test_a_digest_is_read_for_the_matching_archive(self):
        archive = archive_name("0.7.0", "x86_64")
        self.assertEqual(parse_checksum(f"{DIGEST}  {archive}\n", archive), DIGEST)

    def test_a_binary_mode_marker_is_tolerated(self):
        archive = archive_name("0.7.0", "aarch64")
        self.assertEqual(parse_checksum(f"{DIGEST} *{archive}\n", archive), DIGEST)

    def test_a_checksum_for_another_release_is_rejected(self):
        with self.assertRaises(PackagingError):
            parse_checksum(
                f"{DIGEST}  {archive_name('0.6.0', 'x86_64')}\n",
                archive_name("0.7.0", "x86_64"),
            )

    def test_a_checksum_for_the_other_architecture_is_rejected(self):
        with self.assertRaises(PackagingError):
            parse_checksum(
                f"{DIGEST}  {archive_name('0.7.0', 'aarch64')}\n",
                archive_name("0.7.0", "x86_64"),
            )

    def test_a_malformed_digest_is_rejected(self):
        archive = archive_name("0.7.0", "x86_64")
        with self.assertRaises(PackagingError):
            parse_checksum(f"not-a-digest  {archive}\n", archive)

    def test_an_empty_checksum_file_is_rejected(self):
        with self.assertRaises(PackagingError):
            parse_checksum("", archive_name("0.7.0", "x86_64"))


class RenderTests(unittest.TestCase):
    def test_bundled_unrar_license_is_distributed_and_installed(self):
        root = pathlib.Path(__file__).resolve().parent.parent
        license_text = (root / "data/licenses/UnRAR.txt").read_text()
        self.assertIn("Alexander Roshal", license_text)
        self.assertIn("re-create RAR compression algorithm", license_text)
        workflow = (root / ".github/workflows/release.yml").read_text()
        self.assertIn('data/licenses/UnRAR.txt "dist/$package/"', workflow)
        for path in ["PKGBUILD.in", "strata-bin/PKGBUILD", "strata-rc-bin/PKGBUILD"]:
            template = (root / "packaging/aur" / path).read_text()
            self.assertIn("LicenseRef-UnRAR", template)
            self.assertIn('${pkgdir}/usr/share/licenses/${pkgname}/UnRAR.txt', template)

    def test_every_placeholder_is_substituted(self):
        self.assertEqual(render("@A@/@B@", {"A": "one", "B": "two"}), "one/two")

    def test_an_unrendered_placeholder_is_rejected(self):
        with self.assertRaises(PackagingError) as error:
            render("@A@/@FORGOTTEN@", {"A": "one"})
        self.assertIn("FORGOTTEN", str(error.exception))

    def test_committed_packages_match_template_and_srcinfo(self):
        root = pathlib.Path(__file__).resolve().parent.parent
        template = (root / "packaging/aur/PKGBUILD.in").read_text()
        for pkgname in PACKAGES:
            directory = root / "packaging/aur" / pkgname
            pkgbuild = (directory / "PKGBUILD").read_text()
            srcinfo = (directory / ".SRCINFO").read_text()
            release_ver = pkgbuild_field(pkgbuild, "_releasever")
            pkgrel = int(pkgbuild_field(pkgbuild, "pkgrel"))
            checksums = {
                "x86_64": pkgbuild_array(pkgbuild, "sha256sums_x86_64")[0],
                "aarch64": pkgbuild_array(pkgbuild, "sha256sums_aarch64")[0],
            }
            expected = render(
                template,
                package_values(pkgname, release_ver, pkgrel, checksums),
            )
            self.assertEqual(pkgbuild, expected)
            self.assertEqual(
                srcinfo_values(srcinfo, "pkgver"),
                [package_version(release_ver)],
            )
            self.assertEqual(srcinfo_values(srcinfo, "pkgrel"), [str(pkgrel)])
            self.assertEqual(
                srcinfo_values(srcinfo, "depends"),
                pkgbuild_array(pkgbuild, "depends"),
            )
            self.assertEqual(
                srcinfo_values(srcinfo, "optdepends"),
                pkgbuild_array(pkgbuild, "optdepends"),
            )

    def test_committed_gtk4_packages_retain_gtk4_runtime_dependencies(self):
        root = pathlib.Path(__file__).resolve().parent.parent
        for pkgname in PACKAGES:
            directory = root / "packaging/aur" / pkgname
            pkgbuild = (directory / "PKGBUILD").read_text()
            srcinfo = (directory / ".SRCINFO").read_text()
            release_ver = pkgbuild_field(pkgbuild, "_releasever")
            if core_version_tuple(release_ver) > LAST_GTK4_RELEASE:
                continue
            pkgbuild_depends = set(pkgbuild_array(pkgbuild, "depends"))
            srcinfo_depends = set(srcinfo_values(srcinfo, "depends"))
            self.assertLessEqual(GTK4_REQUIRED_DEPENDS, pkgbuild_depends)
            self.assertLessEqual(GTK4_REQUIRED_DEPENDS, srcinfo_depends)
            pkgbuild_optdepends = set(pkgbuild_array(pkgbuild, "optdepends"))
            srcinfo_optdepends = set(srcinfo_values(srcinfo, "optdepends"))
            self.assertLessEqual(GTK4_OPTIONAL_DEPENDS, pkgbuild_optdepends)
            self.assertLessEqual(GTK4_OPTIONAL_DEPENDS, srcinfo_optdepends)

    def test_package_installs_the_plugins_a_release_archive_bundles(self):
        root = pathlib.Path(__file__).resolve().parent.parent
        bundled = root / "data/plugins"
        shipped = {
            str(path.relative_to(bundled)) for path in bundled.rglob("*") if path.is_file()
        }
        for plugin in (path.name for path in bundled.iterdir() if path.is_dir()):
            self.assertIn(f"{plugin}/manifest.toml", shipped)
        pkgbuild = render(
            (root / "packaging/aur/PKGBUILD.in").read_text(),
            package_values(
                "strata-bin", "1.3.0", 1, {"x86_64": DIGEST, "aarch64": OTHER_DIGEST}
            ),
        )
        for bundles_plugins in (True, False):
            with (
                self.subTest(bundles_plugins=bundles_plugins),
                tempfile.TemporaryDirectory() as directory,
            ):
                work = pathlib.Path(directory)
                dist = work / "src/strata-1.3.0-x86_64-unknown-linux-gnu"
                dist.mkdir(parents=True)
                for name in ("strata", "LICENSE", "THIRD_PARTY_LICENSES.md"):
                    (dist / name).write_text(name)
                if bundles_plugins:
                    shutil.copytree(bundled, dist / "plugins")
                    for path in [dist / "plugins", *(dist / "plugins").rglob("*")]:
                        path.chmod(0o700 if path.is_dir() else 0o600)
                (work / "PKGBUILD").write_text(pkgbuild)
                subprocess.run(
                    [
                        "bash",
                        "-ec",
                        'warning() { :; }; source "$1/PKGBUILD"; '
                        "srcdir=$1/src pkgdir=$1/pkg CARCH=x86_64; package",
                        "bash",
                        str(work),
                    ],
                    check=True,
                    capture_output=True,
                    text=True,
                )
                self.assertTrue((work / "pkg/usr/bin/strata").is_file())
                installed = work / "pkg/usr/share/strata/plugins"
                found = [installed, *installed.rglob("*")] if installed.exists() else []
                self.assertEqual(
                    {str(path.relative_to(installed)) for path in found if path.is_file()},
                    shipped if bundles_plugins else set(),
                )
                self.assertEqual(
                    {(path.stat().st_mode & 0o777, path.is_dir()) for path in found},
                    {(0o755, True), (0o644, False)} if bundles_plugins else set(),
                )


class PackageValuesTests(unittest.TestCase):
    def setUp(self):
        self.checksums = {"x86_64": DIGEST, "aarch64": OTHER_DIGEST}

    def test_the_stable_package_tracks_the_stable_channel(self):
        values = package_values("strata-bin", "0.7.0", 1, self.checksums)

        self.assertEqual(values["PKGVER"], "0.7.0")
        self.assertEqual(values["RELEASEVER"], "0.7.0")
        self.assertEqual(values["CHANNEL"], "stable")
        self.assertEqual(values["ALTERNATE"], "strata-rc-bin")

    def test_no_package_names_a_pacman_update_command(self):
        for pkgname in PACKAGES:
            values = package_values(pkgname, "0.7.0", 1, self.checksums)
            self.assertNotIn("UPDATE_COMMAND", values)

    def test_the_rc_package_keeps_the_unmangled_release_version(self):
        values = package_values("strata-rc-bin", "0.8.0-rc.1", 1, self.checksums)

        self.assertEqual(values["PKGVER"], "0.8.0rc.1")
        self.assertEqual(
            values["RELEASEVER"],
            "0.8.0-rc.1",
            "the download URL must use the real release tag, not the mangled pkgver",
        )
        self.assertEqual(values["CHANNEL"], "rc")
        self.assertEqual(values["ALTERNATE"], "strata-bin")

    def test_each_architecture_keeps_its_own_checksum(self):
        values = package_values("strata-bin", "0.7.0", 1, self.checksums)

        self.assertEqual(values["SHA256_X86_64"], DIGEST)
        self.assertEqual(values["SHA256_AARCH64"], OTHER_DIGEST)

    def test_each_release_depends_on_the_libraries_it_was_built_with(self):
        template = (
            pathlib.Path(__file__).resolve().parent.parent / "packaging/aur/PKGBUILD.in"
        ).read_text()
        for version, uses_gtk4, uses_poppler in (
            ("1.2.2", True, True),
            ("1.2.2-rc.1", True, True),
            ("1.3.0-rc.1", False, True),
            ("1.5.0", False, True),
            ("1.5.1", False, False),
            ("1.6.0-rc.1", False, False),
        ):
            with self.subTest(version=version):
                pkgbuild = render(
                    template, package_values("strata-bin", version, 1, self.checksums)
                )
                depends = set(pkgbuild_array(pkgbuild, "depends"))
                optdepends = set(pkgbuild_array(pkgbuild, "optdepends"))
                self.assertEqual(GTK4_REQUIRED_DEPENDS <= depends, uses_gtk4)
                self.assertEqual(GTK4_OPTIONAL_DEPENDS <= optdepends, uses_gtk4)
                self.assertEqual("libxkbcommon" in depends, not uses_gtk4)
                self.assertEqual("poppler-glib" in depends, uses_poppler)
                self.assertEqual("cairo" in depends, uses_poppler and not uses_gtk4)
                if not uses_gtk4:
                    self.assertFalse(
                        {d for d in depends | optdepends if "gtk" in d or "gst" in d}
                    )

    def test_the_packages_name_each_other_as_alternates(self):
        for pkgname, package in PACKAGES.items():
            self.assertEqual(PACKAGES[package["alternate"]]["alternate"], pkgname)


class ReleaseVersionTests(unittest.TestCase):
    def test_a_leading_v_and_surrounding_space_are_removed(self):
        self.assertEqual(release_version("  v0.8.0-rc.1 "), "0.8.0-rc.1")

    def test_an_invalid_version_is_rejected(self):
        with self.assertRaises(PackagingError):
            release_version("main")

    def test_stable_rejects_prereleases(self):
        with self.assertRaises(PackagingError):
            stable_release_version("0.10.0-rc.1")

    def test_preview_accepts_final_and_staged_prereleases(self):
        for version in ("0.9.0", "0.10.0-alpha.1", "0.10.0-beta.2", "0.10.0-rc.3"):
            self.assertEqual(preview_release_version(version), version)

    def test_preview_rejects_nightly(self):
        with self.assertRaises(PackagingError):
            preview_release_version("0.10.0-nightly.20260901")


if __name__ == "__main__":
    unittest.main()
