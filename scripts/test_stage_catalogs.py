import json
from pathlib import Path
import tempfile
import unittest

from scripts.stage_catalogs import read, stage


class CloudSync(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.data = Path(temp.name)
        self.generated = self.data / "generated"
        self.generated.mkdir()
        self.state = self.data / "sync_state.json"
        self.state.write_text(json.dumps(dict(engineVersion="1", engineCommit="a"*40,
                                              pob2Commit="b"*40, webGeneratedAt="saved")))
        for folder, stamp in ((self.data, "old"), (self.generated, "new")):
            for name, field in (("meta_builds.json", "archetypes"), ("craft_pools.json", "categories")):
                (folder / name).write_text(json.dumps({"generated_at": stamp, field: [1]}))

    def test_timestamps_alone_leave_tree_identical(self):
        before = {p: p.read_bytes() for p in self.data.glob("*.json")}
        stage(self.data, self.generated, "1", "a"*40, "b"*40)
        for path, contents in before.items():
            self.assertEqual(path.read_bytes(), contents)

    def test_real_changes_and_engine_pin_preserve_web_state(self):
        name = "meta_builds.json"
        (self.generated / name).write_text('{"archetypes":[2],"generated_at":"new"}')
        stage(self.data, self.generated, "2", "c"*40, "b"*40)
        self.assertEqual(read(self.data / name)["archetypes"], [2])
        self.assertEqual(read(self.data / "craft_pools.json")["generated_at"], "old")
        self.assertEqual(read(self.state)["engineCommit"], "c"*40)
        self.assertEqual(read(self.state)["webGeneratedAt"], "saved")

    def test_invalid_export_or_revision_stops_sync(self):
        with self.assertRaises(ValueError):
            stage(self.data, self.generated, "1", "main", "b"*40)
        (self.generated / "meta_builds.json").write_text('{"archetypes":[]}')
        with self.assertRaises(ValueError):
            stage(self.data, self.generated, "1", "a"*40, "b"*40)
