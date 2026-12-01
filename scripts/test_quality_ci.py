# SPDX-License-Identifier: MIT

import contextlib
import copy
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import quality_ci as quality

FAKE_BIN = f"""#!{sys.executable}
import json, os, sys
names, args = ['a', 'b', 'c', 'd', 'ignored'], sys.argv[1:]
filters = [a for a in args if not a.startswith('-') and a != 'unstable-options']
sel = [n for n in names if not filters or n in filters]
if '--ignored' in args: sel = [n for n in sel if n == 'ignored']
if '--list' in args:
    for n in sel: print(n + ': test')
    sys.exit(0)
if '-Z' in args and 'RUSTC_BOOTSTRAP' not in os.environ: sys.exit('nightly only')
open(os.environ['RECORD'], 'a').write(json.dumps(dict(display=os.environ.get('DISPLAY'), selected=sel,
    wayland=os.environ.get('WAYLAND_DISPLAY'), bus=os.environ.get('DBUS_SESSION_BUS_ADDRESS'),
    gtk_a11y=os.environ.get('GTK_A11Y'), bin_exe=os.environ.get('CARGO_BIN_EXE_strata'),
    threads=next((a for a in args if a.startswith('--test-threads=')), None))) + '\\n')
if os.environ.get('FAIL_TEST') in sel: print("thread 'x' panicked at src/fixture.rs:1:1:\\nboom"); sys.exit(101)
if '--report-time' in args:
    for n in sel:
        if n == 'b': print('test b ... \\nrunning 1 test\\ntest b ... ok\\n\\nok <2.00s>')
        elif n == 'c': print('test c - should panic ... \\nthread panicked\\nok <0.20s>')
        elif n != 'ignored': print(f'test {{n}} ... ok <0.20s>')
if os.environ.get('SUMMARY') != 'none':
    ran = 0 if os.environ.get('SUMMARY') == 'empty' else len(sel)
    ign = int('ignored' in sel and ran > 0)
    print(f'test result: ok. {{ran-ign}} passed; 0 failed; {{ign}} ignored; 0 measured; 0 filtered out; finished in 0.01s')
"""


class QualityCiTests(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.root = Path(d.name)
        self.bundle, self.reports, self.record = self.root / "bundle", self.root / "reports", self.root / "record.jsonl"
        self.bundle.mkdir(); (self.root / "scripts").mkdir(); (self.root / "scripts/quality-durations.json").write_text("{}")
        self.executable = self.bundle / "test-0"
        self.executable.write_text(FAKE_BIN); self.executable.chmod(0o755)
        self.plan = dict(version=1, commit="fixture", source_key="source", image_key="image", binaries=[dict(
            file="test-0", target="fixture", sha256=quality.digest(self.executable),
            tests=["a", "b", "c", "d", "ignored"], ignored=["ignored"], shards=[["a"], ["b", "c", "d", "ignored"]],
        )])
        self.plan_path = self.bundle / "plan.json"
        self.plan_path.write_text(json.dumps(self.plan))
        for p in (
            *(patch.object(quality, k, v) for k, v in (("ROOT", self.root), ("BUNDLE", self.bundle), ("REPORTS", self.reports), ("LOCAL", self.root / "local"), ("SHARDS", 2))),
            patch.dict(quality.os.environ, STRATA_QUALITY_COMMIT="fixture", RECORD=str(self.record), DISPLAY=":0", WAYLAND_SOCKET="7", DBUS_STARTER_ADDRESS="unix:path=/desktop"),
            patch.object(quality, "test_source_key", return_value="source"), patch.object(quality, "image_key", return_value="image"),
        ):
            p.start(); self.addCleanup(p.stop)

    def run_all(self, lanes=1):
        with contextlib.redirect_stdout(io.StringIO()):
            for s in range(quality.SHARDS): quality.run(s, lanes)

    def verify(self):
        with contextlib.redirect_stdout(io.StringIO()): quality.verify(self.plan_path, self.reports)

    def test_lanes_headless_execution_and_partition_balance(self):
        self.run_all(lanes=2); self.verify()
        runs = [json.loads(l) for l in self.record.read_text().splitlines()]
        self.assertEqual(sorted(n for r in runs for n in r["selected"]), self.plan["binaries"][0]["tests"])
        for r in runs:
            self.assertEqual((r["display"], r["wayland"], r["bus"], r["gtk_a11y"], r["threads"]),
                             (None, "strata-test-no-wayland", "unix:path=/nonexistent/strata-test-no-bus", None, "--test-threads=1"))
        self.assertEqual(json.loads((self.reports / "shard-0.json").read_text())["binaries"][0]["passed"], ["a"])
        self.assertEqual(json.loads((self.reports / "shard-1.json").read_text())["binaries"][0]["ignored"], ["ignored"])
        names = ["a", *[f"t_{i}" for i in range(20)]]
        for dur in (0, 154, 1000):
            w = {"a": dur, "t_0": 25}
            sh = quality.partition(names, w)
            self.assertEqual(sh, quality.partition(list(reversed(names)), w))
            self.assertLessEqual(abs(sum(w.get(n, 1) for n in sh[0]) - sum(w.get(n, 1) for n in sh[1])), max(w.values()))
        self.assertEqual(quality.partition(["e", "f", "g"], {}), [["e", "g"], ["f"]])

    def test_plan_report_inventory_and_lane_error_rejections(self):
        for mut in (
            lambda p: p["binaries"][0]["shards"][0].append("a"), lambda p: p["binaries"][0]["shards"][0].append("extra"),
            lambda p: p["binaries"][0]["shards"][0].remove("a"), lambda p: p["binaries"][0].update(file="../test-0"),
            lambda p: p["binaries"].append(copy.deepcopy(p["binaries"][0])), lambda p: p["binaries"][0]["ignored"].extend(["b", "c", "d"]),
        ):
            plan = copy.deepcopy(self.plan); mut(plan)
            with self.assertRaises(ValueError): quality.validate_plan(plan)

        self.run_all()
        path = self.reports / "shard-0.json"
        orig = path.read_text()
        for mut in (
            lambda r: r.update(shard=1), lambda r: r.update(plan_sha256="stale"),
            lambda r: r["binaries"][0]["passed"].append("a"), lambda r: r["binaries"][0]["passed"].clear(),
            lambda r: r["binaries"][0]["ignored"].append("a"), lambda r: r["binaries"][0]["passed"].append("extra"),
        ):
            rep = json.loads(orig); mut(rep); path.write_text(json.dumps(rep))
            with self.assertRaises(ValueError): self.verify()
        path.unlink()
        with self.assertRaises(ValueError): self.verify()
        path.write_text(orig); (self.reports / "shard-extra.json").write_text(orig)
        with self.assertRaises(ValueError): self.verify()

        for env in (dict(FAIL_TEST="a"), dict(SUMMARY="none"), dict(SUMMARY="empty")):
            with patch.dict(quality.os.environ, env), contextlib.redirect_stdout(io.StringIO()), self.assertRaises(ValueError):
                quality.run(0)
            self.assertFalse((self.reports / "shard-0.json").exists())
        out = io.StringIO()
        with patch.dict(quality.os.environ, FAIL_TEST="b"), contextlib.redirect_stdout(out), self.assertRaises(ValueError):
            quality.run(1, lanes=2)
        self.assertTrue("lane 0 FAILED" in out.getvalue() and "lane 1 passed" in out.getvalue() and "boom" in out.getvalue())

        for field, val in (("sha256", "bad"), ("tests", ["wrong"]), ("ignored", [])):
            bad = copy.deepcopy(self.plan); bad["binaries"][0][field] = val; self.plan_path.write_text(json.dumps(bad))
            with self.assertRaises(ValueError): quality.run(0)
        bad = copy.deepcopy(self.plan); bad["commit"] = "other"; self.plan_path.write_text(json.dumps(bad))
        with self.assertRaises(ValueError): quality.run(0)
        for bad_shard in (-1, quality.SHARDS, None):
            with self.assertRaises(ValueError): quality.run(bad_shard)
        for lanes in (0, -1):
            with patch.object(quality, "build") as b, self.assertRaises(ValueError): quality.local(lanes)
            with self.assertRaises(ValueError): quality.run(0, lanes)
            b.assert_not_called()

    def test_build_bundling_local_timings_and_failure_excerpt(self):
        art, cbin = self.root / "compiled-test", self.root / "compiled-strata"
        art.write_bytes(self.executable.read_bytes()); art.chmod(0o755)
        cbin.write_text("#!/bin/sh\nexit 0\n"); cbin.chmod(0o644)
        msgs = [
            dict(reason="compiler-artifact", profile=dict(test=True), executable=str(art), target=dict(name="unit", kind=["test"])),
            dict(reason="compiler-artifact", profile=dict(test=False), executable=str(cbin), target=dict(name="strata", kind=["bin"])),
            dict(reason="compiler-artifact", profile=dict(test=False), executable=str(cbin), target=dict(name="demo", kind=["example"])),
        ]
        real_run, cmds = subprocess.run, []
        def fake_run(cmd, **kw):
            if cmd[0] == "cargo":
                cmds.append(cmd)
                return subprocess.CompletedProcess(cmd, 0, "\n".join(json.dumps(m) for m in msgs) + "\n")
            return real_run(cmd, **kw)

        with patch.object(quality.subprocess, "run", side_effect=fake_run): quality.build()
        self.assertTrue({"--locked", "--workspace", "--all-targets", "--all-features", "--no-run"} <= set(cmds[-1]))
        plan = json.loads(self.plan_path.read_text())
        self.assertEqual(plan["executables"], [dict(file="bin-strata", target="strata", sha256=quality.digest(cbin))])
        cbin.unlink(); self.run_all(lanes=2); self.verify()
        bundled = self.bundle / "bin-strata"
        self.assertTrue(bundled.stat().st_mode & 0o111 and all(json.loads(l)["bin_exe"] == str(bundled) for l in self.record.read_text().splitlines()))

        good = plan["executables"][0]
        for bad in ([{**good, "file": "../bin-strata"}], [{**good, "target": "../s"}], [{**good, "sha256": ""}], [good, good]):
            p2 = copy.deepcopy(plan); p2["executables"] = bad
            with self.assertRaises(ValueError): quality.validate_plan(p2)
        bundled.write_text("#!/bin/sh\nexit 1\n")
        with self.assertRaises(ValueError): quality.run(0)

        cbin.write_text("#!/bin/sh\nexit 0\n")
        out = io.StringIO()
        with patch.object(quality.subprocess, "run", side_effect=fake_run), contextlib.redirect_stdout(out):
            quality.local(lanes=2, timings=True)
        self.assertIn("Verified 4 passed tests exactly once; 1 explicitly ignored by libtest", out.getvalue())
        self.assertEqual(json.loads((self.root / "scripts/quality-durations.json").read_text()), {"a": 0.2, "b": 2.0, "c": 0.2, "d": 0.2})

        ex = quality.failure_excerpt("\n".join([
            "thread 'helper' (1) panicked at src/w.rs:1:1:", "injected", "",
            "thread 'm::fails' (2) panicked at src/m.rs:2:2:", "real cause", "",
            *[f"test m::ok_{i} ... ok" for i in range(40)], "test m::fails ... FAILED",
        ]))
        self.assertTrue("real cause" in ex and "injected" not in ex and ex.endswith("test m::fails ... FAILED"))


if __name__ == "__main__":
    unittest.main()
