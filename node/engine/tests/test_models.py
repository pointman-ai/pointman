"""Every model the engine fetches is pinned to a commit, on a Mac and on Linux, and only that commit counts."""

import unittest
from dataclasses import replace
from unittest import mock

from pointman_voice_engine import models


class ModelTests(unittest.TestCase):
    def test_every_model_is_pinned_to_a_commit_on_both_platforms(self):
        for mac in (True, False):
            with mock.patch.object(models, "ON_MAC", mac):
                for m in models.models_here():
                    self.assertRegex(m.revision, r"^[0-9a-f]{40}$", m.repo)

    def test_a_snapshot_of_another_revision_doesnt_count(self):
        m = replace(models.model("vad"), revision="0" * 40)
        self.assertIsNone(models.local_snapshot(m))


if __name__ == "__main__":
    unittest.main()
