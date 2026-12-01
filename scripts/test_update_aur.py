#!/usr/bin/env python3
"""Tests for `scripts/update_aur.py`."""

from __future__ import annotations

import pathlib
import re
import unittest

from update_aur import (
    PACKAGES, PackagingError, archive_name, package_values, package_version, parse_checksum,
    preview_release_version, release_version, render, stable_release_version,
)

DIGEST, OTHER = "0" * 64, "1" * 64
LAST_GTK4_RELEASE = (1, 2, 2)
GTK4_DEPENDS = {"gstreamer>=1.20", "gst-plugins-base", "gtk4>=4.12", "gtksourceview5"}
GTK4_OPTDEPENDS = {"gst-libav: additional media format playback", "gst-plugins-good: media playback in previews"}


def pkgbuild_field(text: str, name: str) -> str:
    m = re.search(rf"^{re.escape(name)}=(.+)$", text, re.M)
    assert m is not None, f"missing {name}="
    return m.group(1).strip()


def pkgbuild_array(text: str, name: str) -> list[str]:
    m = re.search(rf"^{re.escape(name)}=\((?:([^\n]+)|\n(.*?)\n)\)$", text, re.M | re.S)
    assert m is not None, f"missing {name}=(...)"
    return re.findall(r"'([^']+)'", m.group(1) if m.group(1) is not None else m.group(2))


def srcinfo_values(text: str, name: str) -> list[str]:
    return re.findall(rf"^\t{re.escape(name)} = (.+)$", text, re.M)


class UpdateAurTests(unittest.TestCase):
    def test_versions_checksums_and_template_rendering(self):
        for raw, want in (
            ("0.7.0", "0.7.0"), ("v0.7.0", "0.7.0"), ("0.8.0-rc.1", "0.8.0rc.1"),
            ("0.8.0-beta.2", "0.8.0beta.2"), ("0.8.0-alpha.10", "0.8.0alpha.10"),
            ("0.8.0-nightly.20260901", "0.8.0nightly.20260901"), ("0.8.0-nightly.20260901.2", "0.8.0nightly.20260901.2"),
        ):
            got = package_version(raw)
            self.assertEqual(got, want)
            self.assertFalse(set(got) & set(":/- \t"))
        for bad in ("0.8", "0.8.0.1", "latest", "0.8.0-rc 1", "0.8.0-preview.1", ""):
            with self.assertRaises(PackagingError):
                package_version(bad)

        self.assertEqual(release_version("  v0.8.0-rc.1 "), "0.8.0-rc.1")
        for ver in ("0.9.0", "0.10.0-alpha.1", "0.10.0-beta.2", "0.10.0-rc.3"):
            self.assertEqual(preview_release_version(ver), ver)
        for fn, arg in ((release_version, "main"), (stable_release_version, "0.10.0-rc.1"), (preview_release_version, "0.10.0-nightly.20260901")):
            with self.assertRaises(PackagingError):
                fn(arg)

        x64, arm = archive_name("0.7.0", "x86_64"), archive_name("0.7.0", "aarch64")
        self.assertEqual(parse_checksum(f"{DIGEST}  {x64}\n", x64), DIGEST)
        self.assertEqual(parse_checksum(f"{DIGEST} *{arm}\n", arm), DIGEST)
        for bad in (f"{DIGEST}  {archive_name('0.6.0', 'x86_64')}\n", f"{DIGEST}  {arm}\n", f"bad  {x64}\n", ""):
            with self.assertRaises(PackagingError):
                parse_checksum(bad, x64)

        self.assertEqual(render("@A@/@B@", {"A": "one", "B": "two"}), "one/two")
        with self.assertRaisesRegex(PackagingError, "FORGOTTEN"):
            render("@A@/@FORGOTTEN@", {"A": "one"})

        checksums = {"x86_64": DIGEST, "aarch64": OTHER}
        stable = package_values("strata-bin", "0.7.0", 1, checksums)
        rc = package_values("strata-rc-bin", "0.8.0-rc.1", 1, checksums)
        self.assertEqual((stable["PKGVER"], stable["RELEASEVER"], stable["CHANNEL"], stable["ALTERNATE"], stable["SHA256_X86_64"], stable["SHA256_AARCH64"]),
                         ("0.7.0", "0.7.0", "stable", "strata-rc-bin", DIGEST, OTHER))
        self.assertEqual((rc["PKGVER"], rc["RELEASEVER"], rc["CHANNEL"], rc["ALTERNATE"]), ("0.8.0rc.1", "0.8.0-rc.1", "rc", "strata-bin"))
        for name, pkg in PACKAGES.items():
            self.assertNotIn("UPDATE_COMMAND", package_values(name, "0.7.0", 1, checksums))
            self.assertEqual(PACKAGES[pkg["alternate"]]["alternate"], name)

    def test_committed_packages_unrar_license_and_gtk4_deps(self):
        root = pathlib.Path(__file__).resolve().parent.parent
        lic = (root / "data/licenses/UnRAR.txt").read_text()
        self.assertIn("Alexander Roshal", lic)
        self.assertIn("re-create RAR compression algorithm", lic)
        self.assertIn('data/licenses/UnRAR.txt "dist/$package/"', (root / ".github/workflows/release.yml").read_text())

        template = (root / "packaging/aur/PKGBUILD.in").read_text()
        self.assertIn("LicenseRef-UnRAR", template)
        self.assertIn("${pkgdir}/usr/share/licenses/${pkgname}/UnRAR.txt", template)
        for pkgname in PACKAGES:
            d = root / "packaging/aur" / pkgname
            pkgbuild, srcinfo = (d / "PKGBUILD").read_text(), (d / ".SRCINFO").read_text()
            self.assertIn("LicenseRef-UnRAR", pkgbuild)
            rel, pkgrel = pkgbuild_field(pkgbuild, "_releasever"), int(pkgbuild_field(pkgbuild, "pkgrel"))
            sums = {"x86_64": pkgbuild_array(pkgbuild, "sha256sums_x86_64")[0], "aarch64": pkgbuild_array(pkgbuild, "sha256sums_aarch64")[0]}
            self.assertEqual(pkgbuild, render(template, package_values(pkgname, rel, pkgrel, sums)))
            self.assertEqual((srcinfo_values(srcinfo, "pkgver"), srcinfo_values(srcinfo, "pkgrel")), ([package_version(rel)], [str(pkgrel)]))
            self.assertEqual(srcinfo_values(srcinfo, "depends"), pkgbuild_array(pkgbuild, "depends"))
            self.assertEqual(srcinfo_values(srcinfo, "optdepends"), pkgbuild_array(pkgbuild, "optdepends"))
            core = tuple(int(p) for p in release_version(rel).split("-", 1)[0].split("."))
            if core <= LAST_GTK4_RELEASE:
                self.assertLessEqual(GTK4_DEPENDS, set(pkgbuild_array(pkgbuild, "depends")))
                self.assertLessEqual(GTK4_OPTDEPENDS, set(pkgbuild_array(pkgbuild, "optdepends")))


if __name__ == "__main__":
    unittest.main()
