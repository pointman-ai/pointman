"""On Linux the engine starts itself again with the GPU libraries' folders on the loader's path: as itself, the
package that was started, and with CUDA 12's folders (Whisper's) as well as CUDA 13's (torch's)."""

import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from pointman_voice_engine import libpaths


class LibPathTests(unittest.TestCase):
    def test_the_restart_runs_the_engine_package_itself(self):
        seen = {}
        with mock.patch.object(libpaths.sys, "platform", "linux"), \
                mock.patch.dict(os.environ, {}, clear=False), \
                mock.patch.object(libpaths, "wanted", return_value={"LD_LIBRARY_PATH": "/x"}), \
                mock.patch.object(libpaths.os, "execve", side_effect=lambda exe, argv, env: seen.update(argv=argv, env=env)):
            os.environ.pop(libpaths.DONE, None)
            libpaths.ensure()
        self.assertEqual(seen["argv"][1:3], ["-m", "pointman_voice_engine"])
        self.assertEqual(seen["env"][libpaths.DONE], "1")

    def test_cuda_12_and_13_folders_are_both_found(self):
        with tempfile.TemporaryDirectory() as root:
            site = Path(root) / "lib" / f"python{sys.version_info.major}.{sys.version_info.minor}" / "site-packages"
            for d in ("nvidia/cublas/lib", "nvidia/cudnn/lib", "nvidia/cu13/lib"):
                (site / d).mkdir(parents=True)
            with mock.patch.object(libpaths.sys, "prefix", root):
                found = [Path(p).relative_to(site).as_posix() for p in libpaths._nvidia_libs()]
        self.assertEqual(found, ["nvidia/cu13/lib", "nvidia/cublas/lib", "nvidia/cudnn/lib"])


if __name__ == "__main__":
    unittest.main()
