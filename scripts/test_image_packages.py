# SPDX-License-Identifier: MIT

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "tests/container/install-packages.sh"
SNAPSHOT = "2026/09/11"
SERVER = f"Server = https://archive.archlinux.org/repos/{SNAPSHOT}/$repo/os/$arch\n"


class PinnedPackageTests(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.root = Path(d.name)
        (self.root / "etc/pacman.d").mkdir(parents=True)
        (self.root / "etc/pacman.conf").write_text("[options]\nSigLevel = Required DatabaseOptional\n")
        self.bin = self.root / "bin"
        self.bin.mkdir()
        pacman = self.bin / "pacman"
        pacman.write_text(
            f"#!{sys.executable}\nimport json, os, sys\nfrom pathlib import Path\n"
            "root = Path(os.environ['STRATA_TEST_PACMAN_ROOT'])\n"
            "(root / 'calls.jsonl').open('a').write(json.dumps(sys.argv[1:]) + '\\n')\n"
            "if sys.argv[1:3] == ['-Syy', '--noconfirm'] and os.environ.get('CREATE_INDEXES') == '1':\n"
            "    s = root / 'var/lib/pacman/sync'; s.mkdir(parents=True, exist_ok=True)\n"
            "    (s / 'core.db').write_text('c'); (s / 'extra.db').write_text('e')\n"
            "raise SystemExit(int(os.environ.get('PACMAN_STATUS', '0')))\n"
        )
        pacman.chmod(0o755)

    def run_installer(self, *args, snapshot=SNAPSHOT, create_indexes=False, status=0):
        res = subprocess.run(
            ["sh", str(SCRIPT), *args],
            env={**os.environ, "PATH": f"{self.bin}:{os.environ.get('PATH', os.defpath)}",
                 "STRATA_TEST_ARCH_SNAPSHOT": snapshot, "STRATA_TEST_PACMAN_ROOT": str(self.root),
                 "CREATE_INDEXES": "1" if create_indexes else "0", "PACMAN_STATUS": str(status)},
            text=True, capture_output=True, check=False,
        )
        log = self.root / "calls.jsonl"
        return res, ([json.loads(l) for l in log.read_text().splitlines()] if log.exists() else [])

    def test_indexes_install_and_failure_propagation(self):
        res, calls = self.run_installer("indexes", status=73)
        self.assertEqual((res.returncode, len(calls)), (73, 1))
        res, calls = self.run_installer("indexes", create_indexes=True)
        self.assertEqual((res.returncode, calls[-1]), (0, ["-Syy", "--noconfirm"]))
        self.assertEqual((self.root / "etc/pacman.d/mirrorlist").read_text(), SERVER)
        res, calls = self.run_installer("install", "sway", "python-gobject")
        self.assertEqual((res.returncode, calls[-1]), (0, ["-Su", "--noconfirm", "--needed", "sway", "python-gobject"]))
        res, _ = self.run_installer("install", "sway", status=74)
        self.assertEqual(res.returncode, 74)

    def test_rejects_bad_mirrors_snapshots_unsigned_conf_and_bad_args(self):
        mirror, sync = self.root / "etc/pacman.d/mirrorlist", self.root / "var/lib/pacman/sync"
        for setup in (
            lambda: None,
            lambda: mirror.write_text("Server = https://example.test\n"),
            lambda: (mirror.write_text(SERVER), sync.mkdir(parents=True, exist_ok=True), (sync / "core.db").write_text("c")),
        ):
            setup()
            res, calls = self.run_installer("install", "sway")
            self.assertNotEqual(res.returncode, 0)
            self.assertFalse(calls and calls[-1][:1] == ["-Su"])
            (sync / "core.db").unlink(missing_ok=True)
            mirror.unlink(missing_ok=True)
        for snap in ("latest", "2026/09/11;command", "../09/11"):
            res, calls = self.run_installer("indexes", snapshot=snap)
            self.assertEqual((res.returncode != 0, calls), (True, []))
        (self.root / "etc/pacman.conf").write_text("SigLevel = Never\n")
        res, calls = self.run_installer("indexes")
        self.assertEqual((res.returncode != 0, calls), (True, []))
        for args in ((), ("indexes", "sway"), ("install",), ("unknown",)):
            self.assertNotEqual(self.run_installer(*args)[0].returncode, 0)


if __name__ == "__main__":
    unittest.main()
