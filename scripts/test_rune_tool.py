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
        return subprocess.run(
            ["bash", str(SCRIPT), *args],
            cwd=REPOSITORY,
            capture_output=True,
            text=True,
            check=False,
        )

    def test_help_prints_usage_and_exits_zero(self):
        result = self.run_script("--help")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("./scripts/rune-tool.sh", result.stdout)
        self.assertIn("--perf", result.stdout)
        self.assertIn("--wait-ready-ms", result.stdout)

    def test_rejects_missing_rune_flags_and_invalid_wrapper_options(self):
        for args in (
            (),
            ("--",),
            ("--unknown", "--", "--list-scenes"),
            ("--dir", "docs", "--tree", "canonical", "--", "--list-scenes"),
            ("--dir", "/etc", "--", "--list-scenes"),
            ("--dir", "/workspace/../../etc", "--", "--list-scenes"),
            ("--dir", "/workspace/..", "--", "--list-scenes"),
            ("--wait-ready-ms", "0", "--", "--list-scenes"),
            ("--wait-ready-ms", "abc", "--", "--list-scenes"),
            ("--wait-ready-ms", "600001", "--", "--list-scenes"),
            ("--wait-ready-ms", "18446744073709551615", "--", "--list-scenes"),
            ("--env", "INVALID", "--", "--list-scenes"),
            ("--env", "-u=1", "--", "--list-scenes"),
            ("--env", "--chdir=/", "--", "--list-scenes"),
            ("--env", "FOO=bar\nbaz=1", "--", "--list-scenes"),
        ):
            with self.subTest(args=args):
                result = self.run_script(*args)
                self.assertEqual(result.returncode, 2, (result.stdout, result.stderr))

    def test_release_workflow_guards_rune_usage_prefix(self):
        source = (REPOSITORY / "crates/strata-app/src/rune_tool.rs").read_text(encoding="utf-8")
        usage = re.search(r'^pub\(crate\) const USAGE: &str = "([^"]+)";$', source, re.M).group(1)
        self.assertIn('eprintln!("{USAGE}");', source)
        release = (REPOSITORY / ".github/workflows/release.yml").read_text(encoding="utf-8")
        check = release.split("- name: Check the release binary has no Rune tooling mode", 1)[1].split(
            "\n      - name:", 1
        )[0]
        pattern = re.search(
            r'if strings "target/\$TARGET/release/strata" \| grep -F "([^"]+)"; then', check
        ).group(1)
        self.assertTrue(usage.startswith(pattern), (usage, pattern))


if __name__ == "__main__":
    unittest.main()
