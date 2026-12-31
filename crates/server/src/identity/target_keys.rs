use super::*;

pub(crate) struct Pair {
    pub public: Value,
    records: Vec<(String, Vec<u8>)>,
}

fn name(owner: &str, kind: &str, id: &str, variant: &str) -> String {
    format!(
        "target-ssh/{}/{kind}/{id}/{variant}",
        accounts::digest(owner)
    )
}

fn public_line(secret: &[u8]) -> Result<String> {
    let data = keygen(&["-y", "-P", "", "-f", "/dev/stdin"], secret).map_err(|_| UNKNOWN)?;
    let mut fields = std::str::from_utf8(&data)
        .map_err(|_| Error::Internal)?
        .split_whitespace();
    let algorithm = fields.next().ok_or(UNKNOWN)?;
    let key = fields.next().ok_or(UNKNOWN)?;
    Ok(format!("{algorithm} {key}"))
}

pub fn provision(store: &mut Store, kind: &str, target: &Value) -> Result<Option<Pair>> {
    if target["sshKeys"].is_object() {
        return Ok(None);
    }
    let owner = text(target, "ownerId");
    let id = text(target, "id");
    let mut previous = if let Some(key) = target["keyId"].as_u64() {
        match machine_key(store, owner, key, kind, id) {
            Ok(secret) => Some((public_line(&secret)?, secret)),
            Err(Error::Invalid(UNKNOWN)) => None,
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    let mut pair = Pair {
        public: json!({}),
        records: Vec::new(),
    };
    for (variant, compatibility) in [("postQuantum", false), ("compatible", true)] {
        let (key, secret) = if previous
            .as_ref()
            .is_some_and(|(key, _)| key.starts_with("ssh-mldsa44-ed25519 ") != compatibility)
        {
            previous.take().ok_or(Error::Internal)?
        } else {
            let secret = generate(compatibility)?;
            (public(&secret, compatibility)?, secret)
        };
        let name = name(owner, kind, id, variant);
        let data = store
            .seal_credential(&name, &secret)
            .map_err(|_| Error::Internal)?;
        pair.records.push((name, data));
        pair.public[variant] = key.into();
    }
    Ok(Some(pair))
}

impl Pair {
    pub fn save(self, db: &Connection) -> Result<()> {
        for (name, data) in self.records {
            db.execute(
                "INSERT INTO credential_records(name,ciphertext) VALUES (?,?)",
                (name, data),
            )?;
        }
        Ok(())
    }
}

pub fn load(store: &mut Store, owner: &str, kind: &str, id: &str, variant: &str) -> Result<Secret> {
    store
        .read(&name(owner, kind, id, variant))
        .map_err(|_| Error::Internal)?
        .map(Zeroizing::new)
        .ok_or(UNKNOWN.into())
}

pub fn delete(db: &Connection, kind: &str, target: &Value) -> Result<()> {
    for variant in ["postQuantum", "compatible"] {
        let name = name(text(target, "ownerId"), kind, text(target, "id"), variant);
        db.execute("DELETE FROM credential_records WHERE name=?", [name])?;
    }
    Ok(())
}
