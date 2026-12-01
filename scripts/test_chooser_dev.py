"""Development launcher tests without opening windows or modifying desktop services."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CHOOSER = ROOT / "scripts/chooser-dev.sh"


class ChooserLauncherTests(unittest.TestCase):
    def run_target(self, *, env_overrides=None, build_status: int = 0):
        with tempfile.TemporaryDirectory() as directory:
            root, log = Path(directory), Path(directory) / "calls.jsonl"
            for name in ("cargo", "python3"):
                exe = root / name
                exe.write_text(
                    f"#!{sys.executable}\nimport json, os, sys\nfrom pathlib import Path\n"
                    "name = Path(sys.argv[0]).name\n"
                    "open(os.environ['CALL_LOG'], 'a').write(json.dumps([name, sys.argv[1:]]) + '\\n')\n"
                    "sys.exit(int(os.environ['BUILD_STATUS']) if name == 'cargo' else 0)\n",
                    encoding="utf-8",
                )
                exe.chmod(0o755)
            env = {k: v for k, v in os.environ.items() if k not in ("CHOOSER_CASE", "CHOOSER_ARGS")}
            env.update({"PATH": f"{root}:{os.environ['PATH']}", "CALL_LOG": str(log), "BUILD_STATUS": str(build_status), **(env_overrides or {})})
            res = subprocess.run([str(CHOOSER)], cwd=ROOT, env=env, capture_output=True, text=True, check=False)
            return res, ([json.loads(l) for l in log.read_text().splitlines()] if log.exists() else [])

    def test_syntax_default_overrides_and_failed_build(self):
        self.assertEqual(subprocess.run(["bash", "-n", str(CHOOSER)], capture_output=True, text=True).returncode, 0)
        res, calls = self.run_target()
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertEqual(calls, [["cargo", ["build"]], ["python3", ["scripts/portal-test.py", "save", "--binary", "target/debug/strata", "--choices"]]])
        res, calls = self.run_target(env_overrides={"CHOOSER_CASE": "multiple", "CHOOSER_ARGS": "--view list --group-by-type"})
        self.assertEqual((res.returncode, calls[1][1]), (0, ["scripts/portal-test.py", "multiple", "--binary", "target/debug/strata", "--view", "list", "--group-by-type"]))
        res, calls = self.run_target(build_status=1)
        self.assertNotEqual(res.returncode, 0)
        self.assertEqual(calls, [["cargo", ["build"]]])
