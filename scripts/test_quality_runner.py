# SPDX-License-Identifier: MIT

import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import textwrap
import unittest

from image_inputs import REPOSITORY, image_key


class QualityRunnerTests(unittest.TestCase):
    def run_runner(self, phase="all", key=None, engine_name="podman", extra_env=None, options=()):
        with tempfile.TemporaryDirectory() as d:
            root, log = Path(d), Path(d) / "engine.jsonl"
            engine = root / engine_name
            engine.write_text(
                f"#!{sys.executable}\nimport json, os, sys\n"
                f"open({str(log)!r}, 'a').write(json.dumps(dict(args=sys.argv[1:], display=os.getenv('DISPLAY'), "
                "wayland=os.getenv('WAYLAND_DISPLAY'), bus=os.getenv('DBUS_SESSION_BUS_ADDRESS'))) + '\\n')\n"
                "if sys.argv[1:3] == ['image', 'inspect']:\n"
                f" print(json.dumps([{{'Id':'sha256:'+'a'*64,'Os':'linux','Architecture':'amd64','Config':{{'Labels':{{'org.strata.test.inputs':{(image_key() if key is None else key)!r}}},'Env':['RUSTUP_HOME=/opt/rustup']}}}}]))\n"
            )
            engine.chmod(0o755)
            res = subprocess.run(
                [str(REPOSITORY / "scripts/quality.sh"), phase, *options],
                env={**os.environ, "STRATA_CONTAINER_ENGINE": str(engine), "STRATA_QUALITY_IMAGE": "fixture",
                     "DISPLAY": ":0", "WAYLAND_DISPLAY": "wayland-0", "DBUS_SESSION_BUS_ADDRESS": "unix:path=/desktop", **(extra_env or {})},
                capture_output=True, text=True,
            )
            return res, ([json.loads(l) for l in log.read_text().splitlines()] if log.exists() else [])

    def test_phases_docker_shards_provenance_and_option_forwarding(self):
        for phase in ("all", "fmt", "clippy", "test", "features"):
            res, calls = self.run_runner(phase)
            self.assertEqual((res.returncode, [c["args"][0] for c in calls]), (0, ["image", "run"]), res.stderr)
            args = calls[-1]["args"]
            self.assertTrue({"sha256:" + "a" * 64, "--userns=keep-id", "--pids-limit=-1", "CARGO_TARGET_DIR=/cache/build"} <= set(args))
            self.assertIn(f"type=bind,source={REPOSITORY / 'target/quality-container'},target=/cache", args)
            self.assertTrue(all(c["display"] is None and c["wayland"] is None and c["bus"] is None for c in calls))

        res, calls = self.run_runner(engine_name="docker")
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertNotIn("--userns=keep-id", calls[-1]["args"])

        res, calls = self.run_runner("test", options=("--jobs", "3"), extra_env={"STRATA_QUALITY_TASK": "shard", "STRATA_QUALITY_SHARD": "0"})
        args = calls[-1]["args"]
        self.assertEqual((res.returncode, args[-3:]), (0, ["test", "--lanes", "3"]))
        self.assertTrue({"STRATA_QUALITY_TASK", "STRATA_QUALITY_SHARD"} <= set(args))
        self.assertIn("exec", args[args.index("--tmpfs") + 1].split(":", 1)[1].split(","))

        res, calls = self.run_runner("all", options=("--refresh-timings", "--jobs", "12"))
        self.assertEqual((res.returncode, calls[-1]["args"][-4:]), (0, ["all", "--refresh-timings", "--lanes", "12"]))

        res, calls = self.run_runner(key="wrong")
        self.assertEqual((res.returncode != 0, len(calls)), (True, 1))
        for phase, opts, task in (
            ("skip-tests", (), "test"), ("test", ("--jobs",), "test"), ("test", ("--jobs", "0"), "test"),
            ("fmt", ("--jobs", "2"), "test"), ("clippy", ("--refresh-timings",), "test"), ("features", ("--jobs", "2"), "test"),
            ("test", ("--refresh-timings",), "shard"), ("test", ("--jobs", "3"), "build"),
        ):
            res, calls = self.run_runner(phase, options=opts, extra_env={"STRATA_QUALITY_TASK": task})
            self.assertEqual((res.returncode, calls), (2, []))

    def test_ci_workflows_gate_matrix_and_recipe_build_decision(self):
        from quality_ci import SHARDS
        wf = (REPOSITORY / ".github/workflows/ci.yml").read_text()
        jobs = dict(re.findall(r"^  ([\w-]+):\n(.*?)(?=^  [\w-]+:\n|\Z)", wf.split("\njobs:\n", 1)[1], re.M | re.S))
        self.assertIn(f"shard: {list(range(SHARDS))}", jobs["quality-shard"])
        self.assertIn("run: ./scripts/quality.sh test --jobs 3", jobs["quality-shard"])
        self.assertIn("fetch-depth: 0", jobs["quality-build"])
        self.assertNotIn("github.event_name != 'push'", re.search(r"^    if: (.+)$", jobs["quality-build"], re.M).group(1))
        for name in ("quality-shard", "feature-checks", "quality", "qa-smoke", "release-scripts"):
            self.assertIn("github.event_name != 'push'", re.search(r"^    if: (.+)$", jobs[name], re.M).group(1))
        self.assertIn("if: ${{ github.event_name != 'push' }}", (REPOSITORY / ".github/workflows/packaging.yml").read_text())

        gate = jobs["quality"]
        self.assertIn("needs: [quality-build, quality-shard, feature-checks, qa-smoke]", gate)
        # A push checks the feature matrix in the build job, whose cache it saves.
        self.assertIn("if: ${{ github.event_name == 'push' }}\n", jobs["quality-build"].split("- name: Check feature matrices", 1)[1].split("- name:", 1)[0])
        self.assertIn("run: ./scripts/quality.sh features", jobs["feature-checks"])
        gate_script = textwrap.dedent(gate.split("- name: Require successful compilation, lint, shards, feature checks, and QA smoke", 1)[1].split("run: |\n", 1)[1].split("\n      - name:", 1)[0])
        for ev, bld, sh, feat, smk, rc in (
            ("pull_request", "success", "success", "success", "success", 0), ("pull_request", "success", "success", "success", "failure", 1),
            ("pull_request", "success", "success", "success", "skipped", 1), ("pull_request", "success", "failure", "success", "success", 1),
            ("pull_request", "success", "success", "failure", "success", 1), ("pull_request", "success", "success", "skipped", "success", 1),
            ("workflow_dispatch", "success", "success", "success", "skipped", 0), ("workflow_dispatch", "success", "success", "success", "failure", 1),
        ):
            r = subprocess.run(["bash", "-eu", "-c", gate_script], capture_output=True, text=True,
                               env={**os.environ, "EVENT_NAME": ev, "BUILD_RESULT": bld, "SHARD_RESULT": sh,
                                    "FEATURES_RESULT": feat, "QA_SMOKE_RESULT": smk})
            self.assertEqual(r.returncode, rc, r.stderr)

        step = wf.split("- name: Resolve the shared environment or build an explicit recipe update", 1)[1]
        resolve_script = textwrap.dedent(step.split("run: |\n", 1)[1].split("\n      - name:", 1)[0])
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            for name, body in {
                "python3": 'case "$*" in *"image_registry.py environment"*) [ "$PUBLISHED" = 1 ] || exit 1; echo environment_image=ghcr.io/ex/b@sha256:abc;; *"image_base.py build"*) echo build >> "$CALL_LOG"; echo sha256:abc;; *) echo inputs;; esac\n',
                "docker": 'echo "$*" >> "$CALL_LOG"\n',
                "git": 'case "$1" in cat-file) exit "$BASE_STATUS";; diff) exit "$DIFF_STATUS";; esac\n',
            }.items():
                (root / name).write_text("#!/bin/sh\n" + body)
                (root / name).chmod(0o755)
            for pub, diff, base, exp in ((1, 0, 0, "pull"), (0, 1, 0, "build"), (0, 0, 0, "fail"), (0, 1, 1, "fail")):
                log = root / "calls"
                log.write_text("")
                r = subprocess.run(["bash", "-eu", "-c", resolve_script], capture_output=True, text=True,
                                   env={**os.environ, "PATH": f"{root}:{os.defpath}", "PUBLISHED": str(pub), "DIFF_STATUS": str(diff),
                                        "BASE_STATUS": str(base), "BASE_REF": "HEAD^", "GITHUB_OUTPUT": str(root / "out"), "CALL_LOG": str(log)})
                self.assertEqual((r.returncode == 0, log.read_text().startswith(exp)), (exp != "fail", exp != "fail"))

    def test_inner_shell_propagates_phase_failures_and_forwards_lanes(self):
        _, calls = self.run_runner(options=("--jobs", "5"))
        cmd = calls[-1]["args"][calls[-1]["args"].index("bash"):]
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            for name, body in {
                "rustc": "exit 0\n",
                "cargo": 'echo "$*" >> "$CALL_LOG"\ncase "$1" in "$FAIL_PHASE") exit 42;; esac\n',
                "python3": 'echo "python3 $*" >> "$CALL_LOG"\ncase "$1:$FAIL_PHASE" in scripts/quality_ci.py:test) exit 42;; esac\n',
            }.items():
                (root / name).write_text("#!/bin/sh\n" + body)
                (root / name).chmod(0o755)
            for fail in ("fmt", "clippy", "test", "none"):
                log = root / f"{fail}.log"
                r = subprocess.run(cmd, env={**os.environ, "PATH": f"{root}:{os.defpath}", "HOME": str(root),
                                             "CARGO_HOME": str(root / "ch"), "CALL_LOG": str(log), "FAIL_PHASE": fail}, capture_output=True, text=True)
                self.assertEqual(r.returncode, 0 if fail == "none" else 42, r.stderr)
                txt = log.read_text()
                self.assertEqual("quality_ci.py local --lanes 5" in txt, fail in ("test", "none"))
                if fail == "fmt":
                    self.assertNotIn("clippy", txt)

    def test_features_phase_checks_each_platform_feature_and_keeps_unrar_out(self):
        _, calls = self.run_runner("features")
        cmd = calls[-1]["args"][calls[-1]["args"].index("bash"):]
        manifest = (REPOSITORY / "crates/strata-platform/Cargo.toml").read_text()
        features = re.findall(r"^([A-Za-z0-9_-]+) *=", manifest.split("[features]", 1)[1].split("\n[", 1)[0], re.M)
        features.remove("default")
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            for name, body in {
                "rustc": "exit 0\n",
                "python3": "exit 0\n",
                "cargo": 'echo "$*" >> "$CALL_LOG"\n[ "$1" = tree ] && [ -n "$TREE" ] && echo "$TREE"\ncase "$*" in *"$FAIL"*) exit 42;; esac\n',
            }.items():
                (root / name).write_text("#!/bin/sh\n" + body)
                (root / name).chmod(0o755)
            for tree, fail, rc in (("", "no such command", 0), ("unrar v0.5.8", "no such command", 1),
                                   ("strata-qa v1.0.0", "no such command", 1), ("", "--features dnd", 42)):
                log = root / "calls"
                log.write_text("")
                r = subprocess.run(cmd, cwd=REPOSITORY, capture_output=True, text=True,
                                   env={**os.environ, "PATH": f"{root}:{os.defpath}", "HOME": str(root), "CARGO_HOME": str(root / "ch"),
                                        "CALL_LOG": str(log), "TREE": tree, "FAIL": fail})
                self.assertEqual(r.returncode, rc, r.stderr)
                calls = log.read_text()
                # The updater-disabled check runs last, so only a full pass reaches it.
                self.assertEqual("check --locked --workspace --no-default-features" in calls, rc == 0)
                if rc == 0:
                    for feature in features:
                        self.assertIn(f"check -p strata-platform --all-targets --no-default-features --features {feature} --locked", calls)
                    self.assertNotIn("clippy", calls)

    def test_test_binaries_survive_the_pack_and_unpack_steps(self):
        wf = (REPOSITORY / ".github/workflows/ci.yml").read_text()
        def step(name):
            return textwrap.dedent(wf.split(f"- name: {name}\n", 1)[1].split("run: |\n", 1)[1].split("\n      - name:", 1)[0])
        with tempfile.TemporaryDirectory() as d:
            build, shard = Path(d) / "build", Path(d) / "shard"
            bundle = build / "target/quality-bundle"
            bundle.mkdir(parents=True)
            payload = os.urandom(1 << 16)
            for index in range(3):
                (bundle / f"test-{index}").write_bytes(payload + bytes([index]))
                (bundle / f"test-{index}").chmod(0o755)
            (bundle / "plan.json").write_text('{"shards": 4}')
            subprocess.run(["bash", "-eu", "-c", step("Pack test binaries and inventory")], cwd=build, check=True)
            (shard / "target/quality-transfer").mkdir(parents=True)
            (build / "target/quality-transfer/bundle.tar.zst").rename(shard / "target/quality-transfer/bundle.tar.zst")
            subprocess.run(["bash", "-eu", "-c", step("Unpack the test binaries and plan")], cwd=shard, check=True)
            unpacked = shard / "target/quality-bundle"
            self.assertEqual(sorted(p.name for p in unpacked.iterdir()), ["plan.json", "test-0", "test-1", "test-2"])
            self.assertEqual((unpacked / "test-2").read_bytes(), payload + b"\x02")
            self.assertTrue(os.access(unpacked / "test-1", os.X_OK))
            self.assertEqual((unpacked / "plan.json").read_text(), '{"shards": 4}')
            self.assertFalse((shard / "target/quality-transfer/bundle.tar.zst").exists())


if __name__ == "__main__":
    unittest.main()
