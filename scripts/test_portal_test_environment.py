# SPDX-License-Identifier: MIT

import os
from pathlib import Path
import tempfile
import unittest
from unittest import mock

from portal_test_environment import isolated_process_environment


class PortalTestEnvironmentTests(unittest.TestCase):
    def test_isolated_backend_disables_host_accessibility_bus_discovery(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"NO_AT_BRIDGE": "0"}):
            root = Path(d)
            env = isolated_process_environment(root)
        self.assertEqual((env["NO_AT_BRIDGE"], env["GIO_USE_VFS"]), ("1", "local"))
        for k, sub in (("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data"), ("XDG_CACHE_HOME", "cache")):
            self.assertEqual(env[k], str(root / sub))
