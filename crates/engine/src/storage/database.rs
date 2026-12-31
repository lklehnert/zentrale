//! Boot and upgrade the embedded database before any request can reach it.
//! SQLite canonicalizes both the expected and the actual DDL on this machine.
use super::{archive_accounts, DOMAINS, UTC};
use rusqlite::{types::FromSql, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::fmt::Write;
use std::fs::{self, OpenOptions};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const APPLICATION: u32 = u32::from_be_bytes(*b"ZENT");
const VERSION: u32 = 14;
const ROLLUP: &str = include_str!("../usage/rollup.sql");
// Unbound session hashes survive only as import history. They cannot be
// attached to the initial administrator or presented as a login receipt.
const RETIRE_SESSIONS: &str = "INSERT INTO imported_settings SELECT 'unbound-sessions',
        json_group_array(json_array(rowid,token_hash,expires_at))
    FROM legacy_sessions HAVING count(*)>0;
    DROP TABLE legacy_sessions;";

const PREVIOUS_POLICY: &str = "SELECT json_object(
            'shared',EXISTS(SELECT 1 FROM shared_workspaces WHERE kind='project'),
            'chat',(SELECT value FROM imported_settings WHERE name=?1||'model_presets:chat'),
            'project',(SELECT value FROM imported_settings WHERE name=?1||'model_presets:project'),
            'defaults',(SELECT value FROM settings WHERE name='model_defaults'))";
const ASSIGN: &str = "INSERT INTO conversation_grants
        SELECT o.conversation_id,r.user_id,r.permission
        FROM conversation_owners o JOIN conversation_recipients r ON r.group_id=o.origin
        WHERE o.origin<>'' AND r.user_id<>o.user_id;";
const RETIRE_DEFAULTS: &str = "INSERT INTO imported_settings SELECT name,value FROM settings
          WHERE name GLOB 'model_defaults:project:*';
        DELETE FROM settings WHERE name GLOB 'model_defaults:project:*';";

static DDL: LazyLock<String> = LazyLock::new(|| {
    let mut ddl = String::from(include_str!("../schema.sql"));
    for &(table, names, attributes) in DOMAINS {
        let allowed = if names.is_empty() {
            String::new()
        } else {
            format!(" CHECK(kind IN ('{}'))", names.replace(' ', "','"))
        };
        write!(ddl, "
    CREATE TABLE IF NOT EXISTS {table} (
        kind TEXT NOT NULL{allowed},
        id TEXT NOT NULL, parent_id TEXT NOT NULL DEFAULT '',
        data TEXT NOT NULL CHECK(json_valid(data)),
        created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%f+00:00','now')),
        {attributes}
        PRIMARY KEY(kind,id)
    ) STRICT;
    CREATE INDEX IF NOT EXISTS {table}_page ON {table}(kind,parent_id,created_at,id);
    CREATE INDEX IF NOT EXISTS {table}_parent ON {table}(parent_id);
    CREATE INDEX IF NOT EXISTS {table}_agent ON {table}(json_extract(data,'$.agentId')) WHERE json_extract(data,'$.agentId') IS NOT NULL AND json_extract(data,'$.agentId')<>parent_id;
    CREATE INDEX IF NOT EXISTS {table}_scope ON {table}(json_extract(data,'$.projectId')) WHERE json_extract(data,'$.projectId') IS NOT NULL AND json_extract(data,'$.projectId')<>parent_id;
").unwrap();
    }
    ddl.push_str(include_str!("../indexes.sql"));
    ddl.push_str(include_str!("../usage/daily.sql"));
    // The same grouping and per-charge rounding apply during migration and
    // normal writes. Unlinking a deleted chat only changes parent_id.
    for (name, event, row, op) in [
        ("insert", "AFTER INSERT", "NEW", "+"),
        ("delete", "BEFORE DELETE", "OLD", "-"),
        ("remove", "BEFORE UPDATE OF data,created_at", "OLD", "-"),
        ("replace", "AFTER UPDATE OF data,created_at", "NEW", "+"),
    ] {
        let delta = ROLLUP
            .replace("@rows@", &format!("ledger_row={row}.rowid"))
            .replace("@op@", op);
        let cleanup = if op == "-" {
            "DELETE FROM usage_daily WHERE day=substr(OLD.created_at,1,10) AND requests=0;"
        } else {
            ""
        };
        writeln!(
            ddl,
            "CREATE TRIGGER IF NOT EXISTS usage_daily_{name} {event} ON usage_ledger
            WHEN json_type({row}.data,'$.attribution') IS NOT NULL BEGIN
            {delta}
            {cleanup}
            END;"
        )
        .unwrap();
    }
    // The predicate must be identical for SQLite to select this partial index.
    writeln!(ddl, "CREATE INDEX IF NOT EXISTS transcript_offsets ON transcript(parent_id,created_at,id) WHERE kind='message' AND NOT {UTC};").unwrap();
    ddl.push_str(include_str!("../conversations.sql"));
    ddl.push_str(include_str!("../grants.sql"));
    ddl
});

fn scalar<T: FromSql>(db: &Connection, sql: &str) -> rusqlite::Result<T> {
    db.query_row(sql, [], |r| r.get(0))
}

static CATALOG: LazyLock<std::result::Result<String, rusqlite::Error>> = LazyLock::new(|| {
    let db = Connection::open_in_memory()?;
    db.execute_batch(&DDL)?;
    scalar(&db,"SELECT json_group_array(json_array(type,name,sql))
        FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*' AND sql IS NOT NULL AND (type<>'index' OR sql LIKE 'CREATE UNIQUE INDEX%')")
});

fn check(db: &Connection, version: u32) -> Result<()> {
    let catalog = CATALOG.as_ref().map_err(|e| e.to_string())?;
    if let Some(bad) = db
        .query_row(
            include_str!("../validate.sql"),
            (catalog, version, VERSION),
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        return Err(
            format!("incompatible development database schema; missing or changed {bad}").into(),
        );
    }
    Ok(())
}

fn releases(db: &Connection, prefix: &str) -> Result<()> {
    let snapshot: String = db.query_row(PREVIOUS_POLICY, [prefix], |r| r.get(0))?;
    let policy = crate::models::consolidate(&snapshot).ok_or("invalid model policy")?;
    if !policy.is_empty() {
        db.execute("INSERT INTO release_policy(data) VALUES(?)", [policy])?;
    }
    Ok(())
}

fn initialize(db: &mut Connection) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let application: u32 = scalar(&tx, "PRAGMA application_id")?;
    let version: u32 = scalar(&tx, "PRAGMA user_version")?;
    if version == 0 && application == 0 {
        if scalar::<bool>(
            &tx,
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*')",
        )? {
            return Err("incompatible development database schema; migrate to a new file with -migrate-from OLD -db NEW".into());
        }
    } else if application != APPLICATION || !(2..=VERSION).contains(&version) {
        return Err(format!("unsupported SQLite application or schema version {version}").into());
    } else {
        check(&tx, version)?;
    }
    if (2..10).contains(&version) {
        tx.execute_batch(include_str!("../upgrade_grants.sql"))?;
    }
    if (2..5).contains(&version) {
        tx.execute_batch("DROP TABLE IF EXISTS conversation_grants;")?;
    }
    tx.execute_batch(&DDL)?;
    if version != VERSION {
        if version > 0 {
            upgrade(&tx, version)?;
        }
        if version < 4 {
            tx.execute_batch(include_str!("../import_defaults.sql"))?;
        }
        check(&tx, VERSION)?;
        tx.pragma_update(None, "application_id", APPLICATION)?;
        tx.pragma_update(None, "user_version", VERSION)?;
    }
    tx.commit()?;
    Ok(())
}

fn upgrade(db: &Connection, version: u32) -> Result<()> {
    if version < 6 {
        db.execute_batch(include_str!("../import_recipients.sql"))?;
    }
    // Since v5 the grants themselves are authoritative. Replaying a historical
    // recipient list would silently reverse per-chat revocations.
    if version < 5 {
        db.execute_batch("INSERT INTO conversation_grants SELECT conversation_id,user_id,permission FROM conversation_owners;")?;
        db.execute_batch(ASSIGN)?;
    }
    if version < 10 {
        db.execute_batch(include_str!("../retire_recipients.sql"))?;
    }
    if version < 9 {
        db.execute_batch(&archive_accounts("main"))?;
        db.execute_batch("ALTER TABLE users DROP COLUMN can_create_projects;")?;
    }
    if version < 11 {
        db.execute_batch(include_str!("../import_models.sql"))?;
    }
    if version < 12 {
        db.execute_batch(include_str!("../retire_policies.sql"))?;
        db.execute_batch(RETIRE_DEFAULTS)?;
        releases(db, "v11:")?;
    }
    if version < 13 {
        db.execute_batch(RETIRE_SESSIONS)?;
    }
    if version < 14 {
        db.execute_batch(&ROLLUP.replace("@op@", "+").replace(
            "@rows@",
            "ledger_row IN (
            SELECT rowid FROM usage_ledger WHERE json_type(data,'$.attribution') IS NOT NULL)",
        ))?;
    }
    Ok(())
}

fn connect(path: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch("PRAGMA foreign_keys=ON;PRAGMA synchronous=FULL;")?;
    Ok(db)
}

pub fn prepare(path: &Path) -> Result<Connection> {
    prepare_database(path).map_err(|error| {
        if error.downcast_ref::<rusqlite::Error>().and_then(rusqlite::Error::sqlite_error_code)
            == Some(rusqlite::ErrorCode::NotADatabase)
        {
            format!("database {} is not SQLite; import the existing DuckDB into a new SQLite file before starting Zentrale",path.display()).into()
        } else { error }
    })
}

fn prepare_database(path: &Path) -> Result<Connection> {
    if !path.is_absolute() {
        return Err("expected absolute database path".into());
    }
    if path.try_exists()? {
        if !path.is_file() {
            return Err("database path is not a regular file".into());
        }
    } else {
        if path.file_name().is_some_and(|s| s == "zentrale.sqlite")
            && path.with_file_name("zentrale.duckdb").try_exists()?
        {
            return Err(format!("existing zentrale.duckdb found; import it into {} first instead of starting with an empty database",path.display()).into());
        }
        // The WAL and shared memory files inherit the database permissions.
        if let Err(e) = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(path)
        {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(e.into());
            }
        }
    }
    let mut db = connect(path)?;
    initialize(&mut db)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    let mode: String = scalar(&db, "PRAGMA journal_mode=WAL")?;
    if mode != "wal" {
        return Err(format!("SQLite WAL mode unavailable (got {mode})").into());
    }
    Ok(db)
}

// The importer supplies a read-only URI or an isolated recovery copy.
pub(crate) fn migrate(path: &Path, source: &str, original: &Path, compact: bool) -> Result<String> {
    let mut db = prepare(path)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute("ATTACH DATABASE ? AS prior", [source])?;
    let counts = copy(&tx, compact)?;
    for sql in [
        RETIRE_SESSIONS,
        include_str!("../import_recipients.sql"),
        ASSIGN,
        include_str!("../retire_recipients.sql"),
        include_str!("../import_grants.sql"),
        include_str!("../import_defaults.sql"),
        include_str!("../import_models.sql"),
        RETIRE_DEFAULTS,
    ] {
        tx.execute_batch(sql)?;
    }
    releases(&tx, "")?;
    super::credentials::verify_copy(&tx, original, path)?;
    if scalar::<String>(&tx, "PRAGMA main.integrity_check")? != "ok" {
        return Err("target integrity check failed".into());
    }
    if scalar::<bool>(&tx, "SELECT EXISTS(SELECT 1 FROM pragma_foreign_key_check)")? {
        return Err("target foreign key check failed".into());
    }
    tx.commit()?;
    let (busy, frames, written): (i32, i64, i64) =
        db.query_row("PRAGMA main.wal_checkpoint(TRUNCATE)", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
    if busy != 0 || frames != written {
        return Err("could not checkpoint imported database".into());
    }
    db.close().map_err(|(_, err)| err)?;
    Ok(counts)
}

fn copy(db: &Connection, compact: bool) -> Result<String> {
    if scalar::<i64>(db, "PRAGMA prior.user_version")? != 0
        || scalar::<i64>(db, "PRAGMA prior.application_id")? != 0
    {
        return Err("source must be an unversioned Zentrale SQLite database".into());
    }
    if scalar::<String>(db, "PRAGMA prior.quick_check")? != "ok" {
        return Err("source integrity check failed".into());
    }
    let plan = super::import::plan(compact);
    if !scalar::<bool>(db, &plan.validate)? {
        return Err("source contains missing or unrecognized tables, views or columns".into());
    }
    db.execute_batch(plan.prepare)?;
    let mut counts = std::collections::BTreeMap::new();
    for table in plan.tables {
        let name = table.name;
        let target = table.target;
        let n = db
            .execute(&table.sql, [])
            .map_err(|e| format!("migrate {target}: {e}"))? as i64;
        let (expected, matched): (i64, i64) =
            db.query_row(&table.check, [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        if expected != n || expected != matched {
            return Err(format!(
                "verify {target}: expected {expected}, copied {n}, identical {matched}"
            )
            .into());
        }
        *counts.entry(name).or_default() += n;
        if name == "resources" && n > 0 {
            counts.insert(target, n);
        }
    }
    if Some(&scalar::<i64>(db, "SELECT count(*) FROM prior.resources")?) != counts.get("resources")
    {
        return Err("resource routing mismatch".into());
    }
    db.execute_batch(&plan.finish)?;
    Ok(serde_json::to_string(&counts)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_valid_database_can_upgrade() {
        let mut db = Connection::open_in_memory().unwrap();
        initialize(&mut db).unwrap();
        let version = |db: &Connection| scalar::<u32>(db, "PRAGMA user_version").unwrap();
        assert_eq!(version(&db), VERSION);
        db.execute_batch("DROP INDEX resource_recovery; DROP TRIGGER grant_invite;")
            .unwrap();
        assert!(initialize(&mut db)
            .unwrap_err()
            .to_string()
            .contains("grant_invite"));
        assert!(!scalar::<bool>(
            &db,
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='resource_recovery')"
        )
        .unwrap());
        db.execute_batch("PRAGMA user_version=999;").unwrap();
        assert!(initialize(&mut db).is_err());
        assert_eq!(version(&db), 999);
    }
}
