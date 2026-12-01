# SPDX-License-Identifier: MIT

import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import sign_update_manifest as signing

ROOT = Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "tests/fixtures/signed-update"


def test_key(directory, seed=7):
    path = directory / f"test-key-{seed}.pem"
    der = bytes.fromhex("302e020100300506032b657004220420") + bytes([seed]) * 32
    path.write_bytes(b"-----BEGIN PRIVATE KEY-----\n" + base64.b64encode(der) + b"\n-----END PRIVATE KEY-----\n")
    path.chmod(0o600)
    return path, signing.openssl("pkey", "-in", path, "-pubout", "-outform", "DER")[12:].hex()


class SignedUpdateTests(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.directory = Path(d.name)
        self.dist = self.directory / "dist"
        self.dist.mkdir()
        for target in signing.TARGETS:
            (self.dist / f"strata-0.12.0-{target}.tar.gz").write_bytes(b"strata update fixture\n")
        self.key, self.public = test_key(self.directory)

    def manifest(self):
        return signing.manifest_bytes(self.dist, "0.12.0", "a" * 40)

    def test_interop_manifest_binding_and_archive_or_identity_rejections(self):
        manifest = self.manifest()
        sigs = signing.sign_manifest(manifest, [self.key], [self.public])
        self.assertEqual(manifest, (FIXTURES / signing.MANIFEST_NAME).read_bytes())
        self.assertEqual(sigs, (FIXTURES / signing.SIGNATURES_NAME).read_bytes())
        self.assertEqual(self.public, (FIXTURES / "public-key.hex").read_text().strip())
        self.assertNotIn(self.public, json.loads((ROOT / "data/update-keys.json").read_text()))

        parsed = json.loads(manifest)
        self.assertEqual((parsed["repository"], parsed["source_commit"]), ("lgse/strata", "a" * 40))
        self.assertEqual({e["target"] for e in parsed["artifacts"]}, set(signing.TARGETS))
        for e in parsed["artifacts"]:
            raw = (self.dist / e["name"]).read_bytes()
            self.assertEqual((e["size"], e["sha256"]), (len(raw), hashlib.sha256(raw).hexdigest()))

        # Missing, empty, symlinked, oversized, and extra archives must fail.
        path = next(self.dist.glob("*.tar.gz"))
        content = path.read_bytes()
        for mut in (lambda: path.unlink(), lambda: path.write_bytes(b""), lambda: (path.unlink(), path.symlink_to(self.key))):
            mut()
            with self.assertRaises(ValueError):
                self.manifest()
        path.unlink()
        path.write_bytes(content)
        with patch.object(signing, "MAX_ARCHIVE_BYTES", 1), self.assertRaises(ValueError):
            self.manifest()
        (self.dist / "unexpected.tar.gz").write_bytes(b"extra")
        with self.assertRaises(ValueError):
            self.manifest()

        for ver in ("../main", "01.2.3", "1.2.3+local", "1.2.3-rc.0", "1.2.18446744073709551616"):
            with self.assertRaises(ValueError):
                signing.manifest_bytes(self.dist, ver, "a" * 40)
        for commit in ("main", "a" * 39, "A" * 40, "../source"):
            with self.assertRaises(ValueError):
                signing.manifest_bytes(self.dist, "0.12.0", commit)

    def test_dual_signing_cli_security_and_workflow_isolation(self):
        other_key, other_pub = test_key(self.directory, 8)
        self.assertEqual(len(json.loads(signing.sign_manifest(self.manifest(), [self.key, other_key], [self.public, other_pub]))["signatures"]), 2)
        for keys, trusted in (([self.key], []), ([self.key], [other_pub]), ([self.key, self.key], [self.public])):
            with self.assertRaises(ValueError):
                signing.sign_manifest(self.manifest(), keys, trusted)

        env = {k: v for k, v in os.environ.items() if k not in ("UPDATE_SIGNING_KEY", "UPDATE_SIGNING_KEY_NEXT")}
        cmd = ["python3", str(ROOT / "scripts/sign_update_manifest.py"), "--directory", str(self.dist), "--version", "0.12.0", "--source-commit", "a" * 40]
        self.assertNotEqual(subprocess.run(cmd, env=env, capture_output=True).returncode, 0)
        self.assertFalse((self.dist / signing.MANIFEST_NAME).exists())

        trusted_path = self.directory / "keys.json"
        trusted_path.write_text(json.dumps([self.public]))
        env["UPDATE_SIGNING_KEY"] = self.key.read_text()
        res = subprocess.run(cmd + ["--trusted-keys", str(trusted_path)], env=env, capture_output=True)
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertNotIn(self.key.read_bytes(), res.stdout + res.stderr)
        self.assertEqual((self.dist / signing.MANIFEST_NAME).read_bytes(), self.manifest())
        self.assertNotEqual(subprocess.run(cmd + ["--trusted-keys", str(trusted_path)], env=env, capture_output=True).returncode, 0)

        wf = (ROOT / ".github/workflows/release.yml").read_text()
        job = wf.split("\n  sign:\n", 1)[1].split("\n  release:\n", 1)[0]
        for needle in ("environment: release-signing", "ref: ${{ github.workflow_sha }}", "UPDATE_SIGNING_KEY_NEXT"):
            self.assertIn(needle, job)
        self.assertNotIn("checkout_ref", job)
        self.assertNotIn("RELEASE_DEPLOY_KEY", job)
        self.assertIn("needs: [prepare, build, sign]", wf)


if __name__ == "__main__":
    unittest.main()
