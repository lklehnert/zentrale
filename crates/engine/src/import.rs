//! Both offline importers use an isolated staging directory on the destination
//! filesystem. Only the last hard link makes a verified installation bootable.
use crate::history;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Error, ErrorKind};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

pub(crate) const KEY: &str = ".credentials.key";
const STATE: &str = ".codex";
const COMPANIONS: [&str; 7] = ["", KEY, STATE, "-wal", "-shm", "-journal", ".wal"];

pub(crate) fn adjacent(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn vacant(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
        Ok(_) => Err(Error::new(
            ErrorKind::AlreadyExists,
            format!("destination must not exist: {}", path.display()),
        )),
    }
}

pub struct Import {
    source: PathBuf,
    target: PathBuf,
    staging: PathBuf,
    snapshot: String,
    #[cfg(any(test, feature = "host"))]
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    state_created: bool,
    key_linked: bool,
}

impl Import {
    pub fn begin(source: &str, target: &str, nonce: &str) -> io::Result<Self> {
        let source = Path::new(source).canonicalize()?;
        let path = std::path::absolute(target)?;
        let parent = path
            .parent()
            .ok_or_else(|| Error::other("missing destination directory"))?
            .canonicalize()?;
        let target = parent.join(
            path.file_name()
                .ok_or_else(|| Error::other("missing destination name"))?,
        );
        if !source.is_file() || source.to_str().is_none() || target.to_str().is_none() {
            return Err(Error::other("invalid database path"));
        }
        if target.starts_with(adjacent(&source, STATE))
            || COMPANIONS
                .iter()
                .any(|suffix| target == adjacent(&source, suffix))
        {
            return Err(Error::other(
                "destination overlaps source database or state",
            ));
        }
        for suffix in COMPANIONS {
            vacant(&adjacent(&target, suffix))?;
        }
        if nonce.is_empty() || !nonce.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return Err(Error::other("invalid staging name"));
        }
        let staging = parent.join(format!(".zentrale-import-{nonce}"));
        DirBuilder::new().mode(0o700).create(&staging)?;
        Ok(Self {
            source,
            target,
            staging,
            snapshot: String::new(),
            #[cfg(any(test, feature = "host"))]
            cancelled: Default::default(),
            state_created: false,
            key_linked: false,
        })
    }

    // A clean SQLite database can be opened immutable. With uncheckpointed
    // writes SQLite must recover a writable copy, never the source volume.
    pub fn paths(&mut self, sqlite: bool) -> io::Result<String> {
        let mut input = self.source.clone();
        // The DuckDB driver splits the raw file name at '?' but parses options
        // as a URL. Either delimiter can redirect or disable read-only mode.
        if !sqlite && self.source.to_string_lossy().contains(['?', '#']) {
            return Err(Error::other(
                "move the DuckDB source and its companions to a path without '?' or '#'",
            ));
        }
        if sqlite {
            for suffix in ["-wal", "-journal"] {
                let sidecar = adjacent(&self.source, suffix);
                match fs::symlink_metadata(&sidecar) {
                    Err(e) if e.kind() == ErrorKind::NotFound => continue,
                    Err(e) => return Err(e),
                    Ok(m) if !m.is_file() => return Err(Error::other("invalid SQLite sidecar")),
                    Ok(m) if m.len() == 0 => continue,
                    Ok(_) => {}
                }
                if input == self.source {
                    input = self.staging.join("snapshot");
                    history::copy_file(&self.source, &input)?;
                }
                history::copy_file(&sidecar, &adjacent(&input, suffix))?;
            }
            // Escape the three URI delimiters before adding our own options.
            // Only a private recovery copy may be opened for writing.
            let mode = if input == self.source {
                "ro&immutable=1"
            } else {
                "rw"
            };
            let path = input
                .to_str()
                .ok_or_else(|| Error::other("invalid import path"))?
                .replace('%', "%25")
                .replace('?', "%3F")
                .replace('#', "%23");
            self.snapshot = format!("file:{path}?mode={mode}");
            return Ok(String::new());
        }
        Ok(serde_json::json!({
            "input":input,"database":self.staging.join("database"),
            "plan":crate::storage::import::plan(false)
        })
        .to_string())
    }

    #[cfg(any(test, feature = "host"))]
    pub fn cancel(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    #[cfg(any(test, feature = "host"))]
    pub fn migrate(&self) -> crate::storage::database::Result<String> {
        crate::storage::database::migrate(
            &self.staging.join("database"),
            &self.snapshot,
            &self.source,
            self.cancelled.clone(),
        )
    }

    pub fn sessions(&mut self) -> io::Result<()> {
        let dir = adjacent(&self.target, STATE);
        DirBuilder::new().mode(0o700).create(&dir)?;
        self.state_created = true;
        history::copy(&adjacent(&self.source, STATE), &dir)
    }

    pub fn publish(&mut self) -> io::Result<()> {
        if !self.state_created {
            return Err(Error::other("missing session state"));
        }
        for suffix in COMPANIONS {
            if suffix != STATE {
                vacant(&adjacent(&self.target, suffix))?;
            }
        }
        let parent = File::open(self.target.parent().unwrap())?;
        let db = self.staging.join("database");
        File::open(&db)?.sync_all()?;
        let credential = adjacent(&db, KEY);
        if credential.try_exists()? {
            File::open(&credential)?.sync_all()?;
            fs::hard_link(credential, adjacent(&self.target, KEY))?;
            self.key_linked = true;
        }
        // Persist the session directory and optional key before the database.
        parent.sync_all()?;
        fs::hard_link(db, &self.target)?;
        self.key_linked = false;
        self.state_created = false;
        parent.sync_all()
    }
}

impl Drop for Import {
    fn drop(&mut self) {
        if self.key_linked {
            let _ = fs::remove_file(adjacent(&self.target, KEY));
        }
        if self.state_created {
            let _ = fs::remove_dir_all(adjacent(&self.target, STATE));
        }
        let _ = fs::remove_dir_all(&self.staging);
    }
}
