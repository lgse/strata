# SPDX-License-Identifier: MIT

"""Checks scripts/rune-tool.sh argument handling and the release.yml --rune guard."""

import re
import subprocess
import unittest
from pathlib import Path

REPOSITORY = Path(__file__).resolve().parent.parent
SCRIPT = REPOSITORY / "scripts/rune-tool.sh"


class RuneToolScriptTests(unittest.TestCase):
    def run_script(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(["bash", str(SCRIPT), *args], cwd=REPOSITORY, capture_output=True, text=True, check=False)

    def test_help_rejections_and_release_usage_guard(self):
        res = self.run_script("--help")
        self.assertEqual(res.returncode, 0, res.stderr)
        for flag in ("./scripts/rune-tool.sh", "--perf", "--wait-ready-ms"):
            self.assertIn(flag, res.stdout)
        for bad in (
            (), ("--",), ("--unknown", "--", "--list-scenes"),
            ("--dir", "docs", "--tree", "canonical", "--", "--list-scenes"),
            ("--dir", "/etc", "--", "--list-scenes"), ("--dir", "/workspace/../../etc", "--", "--list-scenes"),
            ("--wait-ready-ms", "0", "--", "--list-scenes"), ("--wait-ready-ms", "600001", "--", "--list-scenes"),
            ("--wait-ready-ms", "abc", "--", "--list-scenes"), ("--env", "INVALID", "--", "--list-scenes"),
            ("--env", "--chdir=/", "--", "--list-scenes"), ("--env", "FOO=bar\nbaz=1", "--", "--list-scenes"),
        ):
            with self.subTest(bad=bad):
                self.assertEqual(self.run_script(*bad).returncode, 2)

        src = (REPOSITORY / "crates/strata-app/src/rune_tool.rs").read_text(encoding="utf-8")
        usage = re.search(r'^pub\(crate\) const USAGE: &str = "([^"]+)";$', src, re.M).group(1)
        self.assertIn('eprintln!("{USAGE}");', src)
        rel = (REPOSITORY / ".github/workflows/release.yml").read_text(encoding="utf-8")
        chk = rel.split("- name: Check the release binary has no Rune tooling mode", 1)[1].split("\n      - name:", 1)[0]
        pat = re.search(r'if strings "target/\$TARGET/release/strata" \| grep -F "([^"]+)"; then', chk).group(1)
        self.assertTrue(usage.startswith(pat), (usage, pat))


if __name__ == "__main__":
    unittest.main()
