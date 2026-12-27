use crate::{Connection, OptionalExtension, Result};
use serde_json::Value;

const KEY: &str = "vm_python_packages";
const DEFAULT: [&str; 1] = ["openpyxl"];
const INVALID: &str = "Bitte gültige PyPI-Paketnamen eingeben.";

pub(crate) fn packages(db: &Connection) -> Result<Vec<String>> {
    let value = db
        .query_row("SELECT value FROM settings WHERE name=?", [KEY], |row| {
            row.get::<_, Value>(0)
        })
        .optional()?;
    value.map_or_else(|| Ok(DEFAULT.map(str::to_owned).into()), |v| names(&v))
}

fn names(value: &Value) -> Result<Vec<String>> {
    let entries = value.as_array().filter(|v| v.len() <= 64).ok_or(INVALID)?;
    let mut names = Vec::with_capacity(entries.len());
    for entry in entries {
        let name = entry.as_str().ok_or(INVALID)?.trim();
        if !zentrale_engine::config::valid_id(name)
            || !name
                .as_bytes()
                .last()
                .is_some_and(u8::is_ascii_alphanumeric)
        {
            return Err(INVALID.into());
        }
        names.push(
            name.split(['-', '_', '.'])
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("-")
                .to_ascii_lowercase(),
        );
    }
    names.sort_unstable();
    names.dedup();
    Ok(names)
}

pub(crate) fn save(db: &Connection, value: &Value) -> Result<Vec<String>> {
    let names = names(value)?;
    db.execute(
        "INSERT INTO settings(name,value) VALUES (?,?) ON CONFLICT(name) DO UPDATE SET value=excluded.value",
        [KEY, &serde_json::json!(names).to_string()],
    )?;
    Ok(names)
}

pub(super) fn worker_arg(db: &Connection) -> Result<Option<String>> {
    let names = packages(db)?;
    Ok((names != DEFAULT).then(|| format!("--python-packages={}", names.join(","))))
}
