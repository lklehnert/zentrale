//! Exercise the offline CLI against the frozen schema, without a running server.
use rusqlite::Connection;
use std::{
    fs, os::unix::fs::DirBuilderExt, path::PathBuf, process::Command, thread, time::Duration,
};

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

#[test]
fn first_start_activates_released_legacy_api_connections() {
    let trial = Trial::new();
    let db = trial.source();
    db.execute_batch(
        r#"INSERT INTO resources(kind,id,data) VALUES
         ('provider','released',json_object('id','released','name','Fixture','kind','redpill',
             'authMode','api','catalogStatus','ready','baseUrl','https://api.redpill.ai/v1',
             'connected',json('false'),'credential','fixture-key')),
         ('provider','revoked',json_object('id','revoked','name','Disabled','kind','openrouter',
             'authMode','browser','catalogStatus','disconnected','baseUrl','https://openrouter.ai/api/v1',
             'credential','revoked-key'));
         INSERT INTO settings VALUES ('model_presets:chat','{
           "configured":true,"presets":[
             {"providerId":"released","modelId":"fixture-model"},
             {"providerId":"revoked","modelId":"fixture-model"}
           ],"defaults":{"main":{"providerId":"released","modelId":"fixture-model"}}
         }');"#,
    )
    .unwrap();
    drop(db);
    trial.run(true);
    fs::create_dir_all(trial.0.join("frontend/dist/app")).unwrap();
    fs::write(trial.0.join("frontend/dist/app/index.html"), "").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_zentrale"))
        .env_clear()
        .current_dir(&trial.0)
        .args(["-db", "new.sqlite", "-addr", "127.0.0.1:0"])
        .spawn()
        .unwrap();
    let copied = Connection::open(trial.0.join("new.sqlite")).unwrap();
    let read = || -> rusqlite::Result<(i64, bool, bool)> {
        copied.query_row(
            "SELECT (SELECT count(*) FROM credential_records WHERE name GLOB 'native/additional/*'),
                    EXISTS(SELECT 1 FROM model_catalog WHERE id='released'
                       AND data->>'nativeEndpoint' IS NOT NULL AND data->>'credential' IS NULL),
                    EXISTS(SELECT 1 FROM model_catalog WHERE id='revoked'
                       AND data->>'nativeEndpoint' IS NULL)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
    };
    for _ in 0..100 {
        if matches!(read(), Ok((1, true, true))) || child.try_wait().unwrap().is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    child.wait().unwrap();
    assert_eq!(read().unwrap(), (1, true, true));
}
