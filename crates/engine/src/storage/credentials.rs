//! Credentials share the installation's SQLite transactions. Only encrypted
//! bytes enter the database, and the adjacent file never contains metadata.
use super::database::Result;
use crate::import::adjacent;
use aes_gcm::{
    aead::{Aead, Payload},
    Aes256Gcm, KeyInit,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use zeroize::Zeroizing;

const MISSING: &str =
    "credential key is missing; restore the original .credentials.key file alongside the database";
const DECRYPT: &str = "credential cannot be decrypted; restore its original credential key";
const SIGNING: &str = "auth/session-signing-key";
const DAEMON: &str = "installation/daemon-token";
type Key = Zeroizing<[u8; 32]>;

fn random<const N: usize>() -> Result<Zeroizing<[u8; N]>> {
    let mut buffer = Zeroizing::new([0; N]);
    getrandom::fill(buffer.as_mut()).map_err(|_| "system randomness unavailable")?;
    Ok(buffer)
}

fn read_key(path: &Path) -> Result<Option<Key>> {
    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let info = file.metadata()?;
    if !info.is_file() || info.permissions().mode() & 0o077 != 0 || info.len() != 32 {
        return Err("credential key must be a private regular 32-byte file (mode 0600)".into());
    }
    let mut key = Key::default();
    file.read_exact(key.as_mut())?;
    if file.read(&mut [0])? != 0 {
        return Err("invalid credential key file".into());
    }
    Ok(Some(key))
}

fn write_key(path: &Path, key: &Key) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(key.as_ref())?;
    file.sync_all()
}

fn load_key(db: &Connection, path: &Path) -> Result<Key> {
    if let Some(key) = read_key(path)? {
        return Ok(key);
    }
    if db.query_row("SELECT EXISTS(SELECT 1 FROM credential_records)", [], |r| {
        r.get::<_, bool>(0)
    })? {
        // A second process may just have published the key and its first record.
        return read_key(path)?.ok_or_else(|| MISSING.into());
    }
    let dir = path.parent().ok_or("missing database directory")?;
    let staging = dir.join(format!(
        ".zentrale-credential-key-{:032x}",
        u128::from_be_bytes(*random()?)
    ));
    let key: Key = random()?;
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&staging)?;
    // Publish only after sync. A concurrent creator may already have won.
    let mut publish = || -> io::Result<()> {
        file.write_all(key.as_ref())?;
        file.sync_all()?;
        match fs::hard_link(&staging, path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            result => result,
        }
    };
    let result = publish();
    fs::remove_file(staging)?;
    result?;
    File::open(dir)?.sync_all()?;
    read_key(path)?.ok_or_else(|| MISSING.into())
}

fn cipher(key: &Key) -> Aes256Gcm {
    Aes256Gcm::new((&**key).into())
}

// The existing Go format prefixes the random nonce and authenticates the
// record name. Preserve the bytes of imported credentials without resealing.
fn seal(cipher: &Aes256Gcm, name: &str, msg: &[u8]) -> Result<Vec<u8>> {
    let nonce = random::<12>()?;
    let aad = format!("zentrale/credential/v1/{name}");
    let encrypted = cipher
        .encrypt(
            (&*nonce).into(),
            Payload {
                msg,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| "cannot encrypt credential")?;
    Ok([nonce.as_slice(), &encrypted].concat())
}

fn open(cipher: &Aes256Gcm, name: &str, data: &[u8]) -> Result<Vec<u8>> {
    let (nonce, msg) = data.split_first_chunk::<12>().ok_or(DECRYPT)?;
    let aad = format!("zentrale/credential/v1/{name}");
    cipher
        .decrypt(
            nonce.into(),
            Payload {
                msg,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| DECRYPT.into())
}

pub fn verify_copy(db: &Connection, source: &Path, target: &Path) -> Result<()> {
    let key = read_key(&adjacent(source, crate::import::KEY))?;
    let cipher = key.as_ref().map(cipher);
    let mut query = db.prepare("SELECT name,ciphertext FROM credential_records")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let clear = open(
            cipher.as_ref().ok_or(MISSING)?,
            row.get_ref(0)?.as_str()?,
            row.get_ref(1)?.as_blob()?,
        )?;
        drop(Zeroizing::new(clear));
    }
    if let Some(key) = key {
        write_key(&adjacent(target, crate::import::KEY), &key)?;
    }
    Ok(())
}

use super::Store;

pub struct Resource<'a> {
    pub kind: &'a str,
    pub id: &'a str,
    pub parent: &'a str,
    pub data: &'a str,
    pub created: &'a str,
}

fn table(kind: &str) -> &'static str {
    super::DOMAINS
        .iter()
        .find(|(_, kinds, _)| kinds.split_whitespace().any(|k| k == kind))
        .map_or("extensions", |(table, _, _)| table)
}

impl Store {
    pub fn new(db: Connection, path: &Path, temporary: bool) -> Result<Self> {
        let path = if temporary {
            None
        } else {
            Some(adjacent(&path.canonicalize()?, crate::import::KEY))
        };
        Ok(Self {
            db,
            path,
            cipher: None,
        })
    }

    fn cipher(&mut self) -> Result<&Aes256Gcm> {
        if self.cipher.is_none() {
            let key = match &self.path {
                Some(path) => load_key(&self.db, path)?,
                None => random()?,
            };
            self.cipher = Some(cipher(&key));
        }
        Ok(self.cipher.as_ref().unwrap())
    }

    pub fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        let value = self
            .db
            .query_row(
                "SELECT ciphertext FROM credential_records WHERE name=?",
                [name],
                |r| r.get::<_, Vec<u8>>(0),
            )
            .optional()?;
        value.map(|v| open(self.cipher()?, name, &v)).transpose()
    }

    pub fn change(&mut self, name: &str, value: Option<&[u8]>, row: Resource<'_>) -> Result<()> {
        self.with_credential(name, value, |tx| {
            if value.is_some() {
                if !row.kind.is_empty()
                    && tx.execute(
                        &super::save(table(row.kind)),
                        (row.kind, row.id, row.parent, row.data, row.created),
                    )? != 1
                {
                    return Err("resource identity changed".into());
                }
            } else if !row.kind.is_empty() {
                tx.execute(
                    &format!("DELETE FROM {} WHERE kind=? AND id=?", table(row.kind)),
                    (row.kind, row.id),
                )?;
            }
            Ok(())
        })
    }

    pub fn with_credential(
        &mut self,
        name: &str,
        value: Option<&[u8]>,
        update: impl FnOnce(&Connection) -> Result<()>,
    ) -> Result<()> {
        let encrypted = value.map(|v| self.seal_credential(name, v)).transpose()?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(data) = encrypted {
            tx.execute("INSERT INTO credential_records VALUES (?,?) ON CONFLICT(name) DO UPDATE SET ciphertext=excluded.ciphertext",(name,data))?;
        } else {
            tx.execute("DELETE FROM credential_records WHERE name=?", [name])?;
        }
        update(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Seal data before borrowing the connection for a larger transaction.
    pub fn seal_credential(&mut self, name: &str, value: &[u8]) -> Result<Vec<u8>> {
        seal(self.cipher()?, name, value)
    }

    pub fn agent_key(
        &mut self,
        agent: &str,
        kind: &str,
        proposed: &[u8],
    ) -> Result<Option<Vec<u8>>> {
        let name = format!("agent-ssh/{agent}/{kind}");
        if !proposed.is_empty() {
            let data = seal(self.cipher()?, &name, proposed)?;
            self.db.execute("INSERT INTO credential_records(name,ciphertext) SELECT ?,?
                WHERE EXISTS(SELECT 1 FROM active_conversations WHERE id=?) ON CONFLICT(name) DO NOTHING",
                (&name,data,agent))?;
        }
        self.read(&name)
    }

    // Read the winning row in the same transaction, including when another
    // process initialized the database between the first lookup and insert.
    pub fn signing_key(&mut self) -> Result<Vec<u8>> {
        if let Some(key) = self.read(SIGNING)? {
            return Ok(key);
        }
        let data = seal(self.cipher()?, SIGNING, random::<32>()?.as_ref())?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute(
            "INSERT INTO credential_records VALUES (?,?) ON CONFLICT(name) DO NOTHING",
            (SIGNING, data),
        )? == 1
        {
            tx.execute("DELETE FROM account_sessions", [])?;
        }
        let stored: Vec<u8> = tx.query_row(
            "SELECT ciphertext FROM credential_records WHERE name=?",
            [SIGNING],
            |r| r.get(0),
        )?;
        tx.commit()?;
        open(self.cipher()?, SIGNING, &stored)
    }

    pub fn identity(&mut self) -> Result<(String, Vec<u8>)> {
        let id = format!("{:032x}", u128::from_be_bytes(*random()?));
        let secret = Zeroizing::new(format!(
            "{:032x}{:032x}",
            u128::from_be_bytes(*random()?),
            u128::from_be_bytes(*random()?)
        ));
        let data = seal(self.cipher()?, DAEMON, secret.as_bytes())?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("INSERT INTO settings(name,value) VALUES ('installation-id',?) ON CONFLICT(name) DO NOTHING",[id])?;
        tx.execute(
            "INSERT INTO credential_records VALUES (?,?) ON CONFLICT(name) DO NOTHING",
            (DAEMON, data),
        )?;
        let id = tx.query_row(
            "SELECT value FROM settings WHERE name='installation-id'",
            [],
            |r| r.get(0),
        )?;
        let stored: Vec<u8> = tx.query_row(
            "SELECT ciphertext FROM credential_records WHERE name=?",
            [DAEMON],
            |r| r.get(0),
        )?;
        let token = open(self.cipher.as_ref().unwrap(), DAEMON, &stored)?;
        tx.commit()?;
        Ok((id, token))
    }
}
