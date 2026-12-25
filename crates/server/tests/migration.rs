//! Exercise the offline CLI against the frozen schema, without a running server.
use rusqlite::Connection;
use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf, process::Command};

struct Trial(PathBuf);

impl Trial {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("zentrale-import-{:x}", getrandom::u64().unwrap()));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }

    fn source(&self) -> Connection {
        let db = Connection::open(self.0.join("old?#%.sqlite")).unwrap();
        db.execute_batch(include_str!("v1.sql")).unwrap();
        db
    }

    fn run(&self, success: bool) -> String {
        let result = Command::new(env!("CARGO_BIN_EXE_zentrale"))
            .current_dir(&self.0)
            .args(["-migrate-from", "old?#%.sqlite", "-db", "new.sqlite"])
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&result.stderr).into_owned();
        assert_eq!(result.status.success(), success, "{err}");
        for entry in fs::read_dir(&self.0).unwrap() {
            assert!(
                !entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".zentrale-import-")
            );
        }
        err
    }
}
impl Drop for Trial {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn recover_wal_without_changing_original_or_replacing_destination() {
    let trial = Trial::new();
    let db = trial.source();
    db.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
        INSERT INTO resources(kind,id,data) VALUES ('custom','a','{}');
        INSERT INTO attachment_blobs VALUES ('chat','','file','{}',X'00FF01');",
    )
    .unwrap();
    let sessions = trial.0.join("old?#%.sqlite.codex");
    fs::create_dir(&sessions).unwrap();
    fs::write(sessions.join("session"), "original").unwrap();
    let files =
        || ["old?#%.sqlite", "old?#%.sqlite-wal"].map(|p| fs::read(trial.0.join(p)).unwrap());
    let original = files();
    trial.run(true);
    assert_eq!(files(), original);
    drop(db);
    let new = trial.0.join("new.sqlite");
    let copy = Connection::open(&new).unwrap();
    let ok: bool = copy
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM extensions WHERE id='a' AND kind='custom') AND
        EXISTS(SELECT 1 FROM attachments WHERE bytes=X'00FF01' AND id='file')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(ok);
    drop(copy);
    let path = trial.0.join("new.sqlite.codex/session");
    assert_eq!(fs::read_to_string(&path).unwrap(), "original");
    fs::write(path, "new").unwrap();
    assert_eq!(
        fs::read_to_string(sessions.join("session")).unwrap(),
        "original"
    );
    let before = fs::read(&new).unwrap();
    assert!(trial.run(false).contains("destination must not exist"));
    assert_eq!(fs::read(new).unwrap(), before);
}

#[test]
fn refuse_unmapped_tables_and_missing_credentials_before_publication() {
    let trial = Trial::new();
    for (change, reason) in [
        ("CREATE TABLE extra(value TEXT)", "unrecognized tables"),
        (
            "DROP TABLE extra; INSERT INTO credential_records VALUES('account', X'0001')",
            "credential key is missing",
        ),
    ] {
        trial.source().execute_batch(change).unwrap();
        let error = trial.run(false);
        assert!(error.contains(reason), "{error}");
        for path in [
            "new.sqlite",
            "new.sqlite.codex",
            "new.sqlite.credentials.key",
        ] {
            assert!(!trial.0.join(path).exists());
        }
    }
}
