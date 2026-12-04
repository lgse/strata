# SPDX-License-Identifier: MIT

import importlib.util
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location("trace_main_io", Path(__file__).with_name("trace-main-io.py"))
AUDIT = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = AUDIT
SPEC.loader.exec_module(AUDIT)

ENV, FIX, RT, SHADERS, LOG = "/tmp/qa-home", "/tmp/qa-fix", "/tmp/qa-rt", "/tmp/qa-sh", "/tmp/qa/strata.log"


class MainThreadAuditTests(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.root = Path(d.name)

    def launch(self, trace, log=""):
        d = self.root / "run/scenario/launch-1"
        d.mkdir(parents=True, exist_ok=True)
        (d / "meta.json").write_text(json.dumps({
            "scenario": "ex/columns", "fixture": FIX, "environment": ENV, "home": f"{ENV}/home",
            "config": f"{ENV}/config", "data": f"{ENV}/data", "cache": f"{ENV}/cache", "state": f"{ENV}/state",
            "runtime": RT, "data_dirs": [f"{ENV}/data-dirs", "/usr/share"], "binary": "/workspace/target/build/debug/strata",
            "harness": [SHADERS, LOG], "started": 100.0, "ready": 200.0,
        }))
        (d / "trace").write_text("".join(line + "\n" for line in trace))
        (d / "strata.log").write_text(log)
        return self.root / "run"

    def test_classification_exceptions_escaped_paths_and_allowlist(self):
        cwd = f"AT_FDCWD<{FIX}>"
        run = self.launch([
            f'150.0 openat({cwd}, "{ENV}/config/strata/settings.toml", O_RDONLY) = 3<{ENV}/config/strata/settings.toml>',
            f'150.1 mkdir("{ENV}/cache/strata/fonts", 0777) = 0',
            f'201.0 openat({cwd}, "/usr/share/icons/index.theme", O_RDONLY) = 7</usr/share/icons/index.theme>',
            f'202.0 write(1<{ENV}/strata.log>, ""..., 120) = 120',
            f'203.8 openat({cwd}, "{SHADERS}/mesa_shader_cache/ab", O_RDONLY) = 19<{SHADERS}/mesa_shader_cache/ab>',
            f'203.9 fstat(2<{LOG}>, {{st_mode=S_IFREG|0644, ...}}) = 0',
            f'150.4 inotify_add_watch(3<anon_inode:inotify>, "{ENV}/home", IN_MODIFY) = 4',
            f'150.5 inotify_add_watch(3<anon_inode:inotify>, "{ENV}/config/strata", IN_MODIFY) = 6',
            f'150.6 statfs("{ENV}/home", {{f_type=TMPFS_MAGIC}}) = 0',
            f'201.3 openat(9<{FIX}/Documents>, "notes.txt", O_RDONLY) = 10<{FIX}/Documents/notes.txt>',
            f'201.6 openat({cwd}, "{ENV}/state/strata/tabs.toml", O_WRONLY|O_CREAT, 0644) = 11<{ENV}/state/strata/tabs.toml>',
            f'201.7 renameat2({cwd}, "{FIX}/a", {cwd}, "{FIX}/b", RENAME_NOREPLACE) = 0',
            f'201.9 getdents64(12<{ENV}/data/Trash/files>, 0x55, 32768) = 48',
            f'202.9 openat({cwd}, "{ENV}/record-files", O_RDONLY) = 14<{ENV}/record-files>',
            f'203.0 statx({cwd}, "{RT}/gvfs/sftp:host=nas/r.txt", 0, 0, 0x1) = 0',
            f'203.3 fstat(17<{FIX}/h \\303\\251>, {{st_mode=S_IFREG|0644}}) = 0',
            f'203.5 close(18<{FIX}/say \\"hi\\" {{\\76>) = 0',
        ])
        report = AUDIT.analyze(run, AUDIT.load_allowlist(AUDIT.ALLOWLIST))
        got = sorted((e["category"], e["phase"], e["call"], e["access"], tuple(e["paths"])) for e in report.as_json())
        self.assertEqual(got, sorted([
            ("user", "startup", "inotify_add_watch", "watch", ("{home}",)),
            ("settings", "startup", "inotify_add_watch", "watch", ("{config}/strata",)),
            ("settings", "startup", "statfs", "read", ("{home}",)),
            ("user", "running", "openat", "read", ("{fixture}/Documents/notes.txt",)),
            ("settings", "running", "openat", "write", ("{state}/strata/tabs.toml",)),
            ("user", "running", "renameat2", "write", ("{fixture}/a", "{fixture}/b")),
            ("user", "running", "getdents64", "read", ("{data}/Trash/files",)),
            ("unclassified", "running", "openat", "read", ("{environment}/record-files",)),
            ("user", "running", "statx", "read", ("{runtime}/gvfs/sftp:host=nas/r.txt",)),
            ("user", "running", "fstat", "read", ("{fixture}/h \u00e9",)),
            ("user", "running", "close", "read", ('{fixture}/say "hi" {>',)),
        ]))
        allow = self.root / "allowlist.toml"
        for entry, msg in (('reason = "x"\ncategory = "user"\npaths = ["{fixture}/*"]', "user paths"), ('category = "settings"', "documented reason"), ('reason = "x"\ncategory = "settings"\nphase = "later"', "phase")):
            allow.write_text(f"[[exception]]\n{entry}\n")
            with self.assertRaisesRegex(ValueError, msg):
                AUDIT.load_allowlist(allow)

    def test_stack_frames_and_watchdog_stalls_are_reported(self):
        tools = self.root / "bin"
        tools.mkdir()
        for name, out in (
            ("readelf", "  LOAD 0x001000 0x0000000000002000 0x0000000000002000 0x005000 0x005000 R E 0x1000"),
            ("nm", "0000000000003000 t strata::ui::window::open_checked\n0000000000004000 t <strata::ui::browser::Pane>::reload"),
        ):
            (tools / name).write_text(f"#!/bin/sh\ncat <<'EOF'\n{out}\nEOF\n"); (tools / name).chmod(0o755)
        run = self.launch([
            f'201.0 statx(AT_FDCWD<{FIX}>, "{FIX}/x", 0, 0, 0x1) = 0',
            " > /usr/lib/libc.so.6(statx+0xe) [0xf00e]",
            " > /workspace/target/build/debug/strata(strata_fs::services::native_fs::native_kind+0x41) [0x1041]",
            " > /workspace/target/build/debug/strata(+0x0) [0x2010]",
            " > /workspace/target/build/debug/strata(+0x0) [0x3020]",
        ], log='WARN UI thread stalled 250 ms in statx("/tmp/x") wchan=-\nWARN UI thread ran again after 300 ms\n')
        AUDIT.SYMBOLS.binaries.clear()
        with patch.dict(os.environ, {"PATH": f"{tools}:{os.environ.get('PATH', os.defpath)}"}):
            report = AUDIT.analyze(run, AUDIT.load_allowlist(AUDIT.ALLOWLIST))
            [entry] = report.as_json()
        self.assertEqual(entry["stacks"], [("strata_fs::services::native_fs::native_kind+0x41", "strata::ui::window::open_checked+0x10", "<strata::ui::browser::Pane>::reload+0x20")])
        self.assertEqual(report.stalls, {"ex/columns": ['UI thread stalled 250 ms in statx("/tmp/x") wchan=-', "UI thread ran again after 300 ms"]})


if __name__ == "__main__":
    unittest.main()
