"""Exercise scripts/dev with synthetic, offline fixtures."""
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
    def test_model_override_is_explicit(self):
        config = dev["model_config"]
        self.assertEqual(config(), ("", "", "", b""))
        url = "https://example.test/v1/chat/completions"
        os.environ["ZENTRALE_CHAT_URL"] = url
        with self.assertRaisesRegex(ValueError, "ZENTRALE_MODEL"):
            config()
        self.key.write_bytes(b"synthetic-token")
        os.environ.update(ZENTRALE_MODEL="main", ZENTRALE_MODELS="another",
                          ZENTRALE_API_KEY_FILE=str(self.key))
        self.assertEqual(config(), (url, "main", "another", b"synthetic-token"))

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
