# SPDX-License-Identifier: MIT

import contextlib
import importlib.util
import io
from pathlib import Path
import re
import tempfile
import tomllib
import unittest

from image_inputs import IMAGE_INPUTS, REPOSITORY, crate_manifests

CONTAINER = REPOSITORY / "tests/container"
HASH = "0123456789abcdef"
ROOT_TOML = '[workspace]\nmembers = ["crates/*", "crates/shims/tests/support/peer"]\n[package]\nname = "app"\n[[test]]\nname = "qa"\npath = "tests/qa.rs"\nharness = false\n[build-dependencies]\nglib-build-tools = "1"\n'
MEMBERS = {
    "crates/app-core": '[package]\nname = "app-core"\nbuild = "codegen.rs"\n',
    "crates/shims": '[package]\nname = "shims"\n[lib]\nname = "shims_lib"\npath = "lib/mod.rs"\n',
    "crates/gallery": '[package]\nname = "gallery"\nbuild = false\n[build-dependencies]\ncc = "1"\n[[example]]\nname = "wiring"\npath = "examples/wiring/main.rs"\n[[bin]]\nname = "gallery"\n[[bin]]\nname = "bless"\n[[bench]]\nname = "frames"\n',
    "crates/shims/tests/support/peer": '[package]\nname = "peer"\n',
}


def stubber():
    spec = importlib.util.spec_from_file_location("stub_workspace", CONTAINER / "stub-workspace.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class ImageDependenciesTests(unittest.TestCase):
    def test_stub_workspace_generation_leftovers_and_cli(self):
        stub = stubber()
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            (root / "Cargo.toml").write_text(ROOT_TOML, encoding="utf-8")
            for member, manifest in MEMBERS.items():
                (root / member).mkdir(parents=True)
                (root / member / "Cargo.toml").write_text(manifest, encoding="utf-8")
            (root / "target/cargo/registry/src/serde").mkdir(parents=True)
            (root / "target/cargo/registry/src/serde/Cargo.toml").write_text('[package]\nname = "serde"\n')

            self.assertEqual(stub.write_stubs(root), ["app", "app-core", "gallery", "shims", "peer"])
            written = {str(p.relative_to(root)): p.read_text() for p in root.rglob("*.rs")}
            main = stub.MAIN
            self.assertEqual(written, {
                "src/lib.rs": "", "src/main.rs": main, "tests/qa.rs": main, "build.rs": main,
                "crates/app-core/src/lib.rs": "", "crates/app-core/src/main.rs": main, "crates/app-core/codegen.rs": main,
                "crates/shims/lib/mod.rs": "", "crates/shims/src/main.rs": main,
                "crates/shims/tests/support/peer/src/lib.rs": "", "crates/shims/tests/support/peer/src/main.rs": main,
                "crates/gallery/src/lib.rs": "", "crates/gallery/src/main.rs": main,
                "crates/gallery/examples/wiring/main.rs": main, "crates/gallery/src/bin/bless.rs": main, "crates/gallery/benches/frames.rs": main,
            })

            target = root / "target/build"
            ours = [f"debug/deps/libapp_core-{HASH}.rlib", f"debug/deps/shims_lib-{HASH}.d", f"debug/deps/qa-{HASH}",
                    f"debug/deps/bless-{HASH}", f"debug/.fingerprint/app-{HASH}", f"debug/build/app-core-{HASH}",
                    "debug/app", "debug/libpeer.rlib", "debug/gallery.d", "debug/examples/wiring"]
            theirs = [f"debug/deps/libserde-{HASH}.rlib", f"debug/deps/application-{HASH}.d",
                      f"debug/.fingerprint/serde-{HASH}", "debug/.cargo-lock", f"debug/build/zstd-sys-{HASH}/out/app"]
            for name in ours + theirs:
                (target / name).parent.mkdir(parents=True, exist_ok=True)
                (target / name).write_text("")
            self.assertEqual(stub.leftovers(root, target), sorted(ours))
            with contextlib.redirect_stderr(io.StringIO()) as err:
                self.assertEqual(stub.main(["leftovers", str(root), str(target)]), 1)
                self.assertIn(ours[0], err.getvalue())
                for name in ours:
                    (target / name).unlink()
                self.assertEqual(stub.main(["leftovers", str(root), str(target)]), 0)
                (root / "Cargo.toml").write_text("[workspace]\nmembers = []\n")
                self.assertEqual(stub.main(["packages", str(root)]), 1)

    def test_dockerfile_inputs_manifests_and_dependency_stage_invariants(self):
        full = (CONTAINER / "Dockerfile").read_text(encoding="utf-8")
        copied = set(re.findall(r"^COPY (tests/container/\S+)", full, re.MULTILINE))
        self.assertIn("tests/container/stub-workspace.py", copied)
        self.assertEqual(copied | {"tests/container/Dockerfile"}, set(IMAGE_INPUTS))
        self.assertTrue(all(n.startswith("tests/container/") for n in IMAGE_INPUTS))

        root = tomllib.loads((REPOSITORY / "Cargo.toml").read_text(encoding="utf-8"))
        members = {p for pat in root["workspace"]["members"] for p in REPOSITORY.glob(f"{pat}/Cargo.toml")}
        self.assertTrue(any(len(p.relative_to(REPOSITORY).parts) > 3 for p in members))
        self.assertEqual(members - set(crate_manifests()), set())
        self.assertIn("!crates/**/Cargo.toml", (REPOSITORY / ".dockerignore").read_text(encoding="utf-8").splitlines())
        self.assertEqual(sorted(stubber().package_names(REPOSITORY)),
                         sorted(tomllib.loads(p.read_text())["package"]["name"] for p in members | {REPOSITORY / "Cargo.toml"}))

        stage = full[full.index("FROM toolchain AS dependencies"):]
        qa = (REPOSITORY / "scripts/qa.sh").read_text(encoding="utf-8")
        runner = "cargo test --locked --features qa,invariant-checks --test qa"
        self.assertIn(runner, qa)
        self.assertIn(f"{runner} --no-run", stage)
        self.assertIn("cargo build --locked -p strata-test-peer --bin strata-test-peer", stage)
        container = (REPOSITORY / "scripts/lib/qa-container.sh").read_text(encoding="utf-8")
        quality = (REPOSITORY / "scripts/quality.sh").read_text(encoding="utf-8")
        for s in (container, quality):
            for needle in ("target=/cache", "--env CARGO_HOME=/cache/cargo", "--env CARGO_TARGET_DIR=/cache/build"):
                self.assertIn(needle, s)
        for needle in ("CARGO_HOME=/cache/cargo", "CARGO_TARGET_DIR=/cache/build", "/cache > /opt/strata-dependencies/cache-path",
                       "CARGO_PROFILE_DEV_DEBUG=0", "CARGO_INCREMENTAL=0", 'auto-clean-frequency = "never"'):
            self.assertIn(needle, stage)
        self.assertNotIn("--workspace", stage)
        self.assertNotIn("--all-features", stage)
        self.assertLess(stage.index("stub-workspace.py stub"), stage.index("cargo fetch"))
        self.assertLess(stage.index("cargo clean"), stage.index("stub-workspace.py leftovers"))
        self.assertLess(stage.index("stub-workspace.py leftovers"), stage.index("mv "))


if __name__ == "__main__":
    unittest.main()
