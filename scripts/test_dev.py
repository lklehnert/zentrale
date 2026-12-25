"""Exercise scripts/dev with synthetic, offline fixtures."""
import json
import os
import runpy
from unittest.mock import patch
import sqlite3
import tempfile
import unittest
from contextlib import closing
from pathlib import Path

dev = runpy.run_path(str(Path(__file__).with_name("dev")))
seed = dev["seed"]


class DevDatabase(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.db = Path(directory.name) / "custom db.sqlite"
        self.key = Path(str(self.db) + ".credentials.key")

    def test_default_has_only_test_admin_and_no_secrets(self):
        name, payload = seed(None)
        self.assertEqual(name, "seed.sqlite")
        with closing(sqlite3.connect(":memory:")) as db:
            db.deserialize(payload[32:])
            self.assertEqual(db.execute("SELECT username, name, role, password_hash FROM users").fetchall(),
                             [("john.doe", "John Doe", "admin", dev["PASSWORD"])])
            for table in ("credential_records", "resources", "user_sessions", "private_ssh_keys"):
                self.assertEqual(db.execute(f"SELECT count(*) FROM {table}").fetchone(), (0,))

    def test_override_preserves_source_and_uses_its_key(self):
        self.db.write_bytes(seed(None)[1][32:])
        with closing(sqlite3.connect(self.db)) as db:
            db.execute("UPDATE users SET username='another'")
            db.execute("INSERT INTO credential_records VALUES('sample',X'00')")
            db.commit()
        original = self.db.read_bytes()
        with self.assertRaisesRegex(ValueError, "missing credential key"):
            seed(self.db)
        self.key.write_bytes(b"x" * 32)
        self.key.chmod(0o644)
        with self.assertRaisesRegex(ValueError, "permissions"):
            seed(self.db)
        self.key.chmod(0o600)
        self.assertEqual(seed(self.db), ("seed.sqlite", b"x" * 32 + original))
        self.assertEqual(self.db.read_bytes(), original)
        self.assertEqual(set(self.db.parent.iterdir()), {self.db, self.key})


    @patch.dict(os.environ, {}, clear=True)
    def test_only_released_openrouter_models_are_bound_in_memory(self):
        with closing(sqlite3.connect(":memory:")) as db:
            db.deserialize(seed(None)[1][32:])
            provider = {"id": "public", "kind": "openrouter", "authMode": "browser",
                        "baseUrl": "https://openrouter.ai/api/v1", "credential": "sk-test-fixture"}
            allowed = {"providerId": "public", "modelId": "org/enabled"}
            secure = {"providerId": "other", "modelId": "org/secure"}
            policy = {"configured": True, "presets": [secure, allowed], "defaults": {"main": secure}}
            db.execute("INSERT INTO settings VALUES('model_presets:chat',?)", (json.dumps(policy),))
            db.execute("INSERT INTO resources(kind,id,parent_id,data) VALUES('provider','public','',?)",
                       (json.dumps(provider),))
            db.commit()
            config = dev["model_config"]
            original = b'x'*32 + db.serialize()
            endpoint, model, extra, key, payload = config("seed.sqlite", original)
            self.assertEqual(endpoint, "https://openrouter.ai/api/v1/chat/completions")
            self.assertEqual((model, extra, key), ("org/enabled", "", b"sk-test-fixture"))
            self.assertEqual(original[32:], db.serialize())
            with closing(sqlite3.connect(":memory:")) as copy:
                copy.deserialize(payload[32:])
                updated = json.loads(copy.execute("SELECT value FROM settings WHERE name='model_presets:chat'").fetchone()[0])
                self.assertEqual(updated["defaults"]["main"], secure)
                self.assertEqual(updated["presets"], [secure, dict(allowed, providerId="native")])
            for override in ({"baseUrl": "https://example.test"}, {"ownerId": "someone"},
                             {"kind": "redpill"}, {"authMode": "device"}):
                db.execute("UPDATE resources SET data=?", (json.dumps(provider | override),))
                db.commit()
                test_payload = b'x'*32 + db.serialize()
                self.assertEqual(config("seed.sqlite", test_payload), ("", "", "", b"", test_payload))

    def test_versioned_db_skips_legacy_import(self):
        with closing(sqlite3.connect(self.db)) as db:
            db.executescript("PRAGMA user_version=13; CREATE TABLE credential_records(name TEXT);")
        self.assertEqual(seed(self.db)[0], "zentrale.sqlite")

    def test_rejects_missing_db_or_pending_wal(self):
        with self.assertRaises(FileNotFoundError):
            seed(self.db)
        self.assertFalse(self.db.exists())
        self.db.write_bytes(seed(None)[1][32:])
        Path(str(self.db) + "-wal").write_bytes(b"changes")
        with self.assertRaisesRegex(ValueError, "WAL"):
            seed(self.db)
