//! OpenSSH is responsible for both key generation and deriving public keys.
//! The service only ever returns a validated public line to the browser.
use super::*;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::process::{Command, Stdio};

mod key_names;
pub(crate) mod target_keys;

type Secret = Zeroizing<Vec<u8>>;

fn keygen(args: &[&str], input: &[u8]) -> io::Result<Secret> {
    let program =
        env::var_os("ZENTRALE_SSH_KEYGEN").unwrap_or_else(|| "/usr/bin/ssh-keygen".into());
    offline_secret(Command::new(program), args, input)
}

fn offline_secret(mut command: Command, args: &[&str], input: &[u8]) -> io::Result<Secret> {
    zentrale_worker::egress::Egress::Offline.enforce(&mut command)?;
    let mut child = command
        .args(args)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let written = child.stdin.take().unwrap().write_all(input);
    let output = child.wait_with_output()?;
    let bytes = Zeroizing::new(output.stdout);
    written?;
    if !output.status.success() {
        return Err(io::Error::other("key command failed"));
    }
    Ok(bytes)
}

fn generate(compat: bool) -> Result<Secret> {
    let dir = env::temp_dir().join(format!("zentrale-ssh-{}", id()?));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|_| Error::Internal)?;
    // OpenSSH requires a filename and appends ".pub" to it. Capture the
    // private output on the child's pipe and discard the redundant public copy.
    let path = dir.join("identity");
    let result = (|| {
        symlink("/proc/self/fd/1", &path).map_err(|_| Error::Internal)?;
        symlink("/dev/null", dir.join("identity.pub")).map_err(|_| Error::Internal)?;
        let mut args = vec![
            "-q",
            "-C",
            "",
            "-N",
            "",
            "-f",
            path.to_str().ok_or(Error::Internal)?,
            "-t",
        ];
        if compat {
            args.extend(["ecdsa", "-b", "521"])
        } else {
            args.push("mldsa44-ed25519")
        }
        // Confirm only our new output symlink in the private directory.
        let out =
            keygen(&args, b"y\n").map_err(|_| "OpenSSH konnte den Schlüssel nicht erstellen.")?;
        let header = b"-----BEGIN OPENSSH PRIVATE KEY-----";
        let offset = out
            .windows(header.len())
            .position(|s| s == header)
            .ok_or(Error::Internal)?;
        Ok(Zeroizing::new(out[offset..].to_vec()))
    })();
    let _ = std::fs::remove_file(dir.join("identity.pub"));
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_dir(dir);
    result
}

fn public(key: &[u8], compat: bool) -> Result<String> {
    let data = keygen(&["-y", "-P", "", "-f", "/dev/stdin"], key)
        .map_err(|_| "OpenSSH konnte den hinterlegten Schlüssel nicht lesen.")?;
    let mut fields = std::str::from_utf8(&data)
        .map_err(|_| Error::Internal)?
        .split_whitespace();
    let expected = if compat {
        "ecdsa-sha2-nistp521"
    } else {
        "ssh-mldsa44-ed25519"
    };
    if fields.next() != Some(expected) {
        return Err("Unerwarteter SSH-Schlüsseltyp.".into());
    }
    Ok(format!(
        "{expected} {}",
        fields.next().ok_or(Error::Internal)?
    ))
}

pub fn keys(store: &mut Store, owner: &str, agent: &str, compatible: bool) -> Result<Value> {
    let (a, permission, archived, _) = chat::header(&store.db, owner, agent, "")?;
    if permission != "owner" || archived || a["role"] != "main" || !config::valid_id(agent) {
        return Err(chat::GONE.into());
    }
    let mut load = |compat| {
        let Some(secret) = secret(
            store,
            agent,
            compat,
            !lifecycle::imported(&a) && (!compat || compatible),
        )?
        else {
            if compat && !compatible {
                return Ok(String::new());
            }
            return Err(chat::GONE.into());
        };
        public(&secret, compat)
    };
    Ok(json!({"publicKey":load(false)?,"compatiblePublicKey":load(true)?,"canEdit":true}))
}

pub fn secret(
    store: &mut Store,
    agent: &str,
    compatible: bool,
    create: bool,
) -> Result<Option<Secret>> {
    let kind = if compatible { "compatible" } else { "hybrid" };
    key(store, agent, kind, compatible, create)
}

fn key(
    store: &mut Store,
    agent: &str,
    kind: &str,
    compatible: bool,
    create: bool,
) -> Result<Option<Secret>> {
    let get = |store: &mut Store, bytes: &[u8]| {
        store
            .agent_key(agent, kind, bytes)
            .map(|v| v.map(Zeroizing::new))
            .map_err(|_| Error::Internal)
    };
    match get(store, &[])? {
        None if create => get(store, &generate(compatible)?),
        other => Ok(other),
    }
}

pub fn repository(
    store: &mut Store,
    agent: &str,
    scope: &str,
    create: bool,
) -> Result<Option<Secret>> {
    if scope.len() != 64 || !scope.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::Internal);
    }
    key(store, agent, &format!("repo/{scope}"), true, create)
}

pub fn repository_public(secret: &[u8]) -> Result<String> {
    public(secret, true)
}

#[derive(Default)]
pub struct Temporary {
    main: Option<Secret>,
    compatible: Option<Secret>,
}

impl Temporary {
    pub fn guest(&mut self) -> Result<goose::GuestIdentity> {
        if self.main.is_none() {
            self.main = Some(generate(false)?);
        }
        Ok(goose::GuestIdentity {
            keys: self
                .main
                .iter()
                .chain(self.compatible.iter())
                .map(|key| Zeroizing::new(key.to_vec()))
                .collect(),
            hosts: String::new(),
            repositories: Vec::new(),
        })
    }

    pub fn keys(&mut self, compatible: bool) -> Result<Value> {
        if self.main.is_none() {
            self.main = Some(generate(false)?)
        }
        if compatible && self.compatible.is_none() {
            self.compatible = Some(generate(true)?)
        }
        let main = public(self.main.as_ref().unwrap(), false)?;
        let other = self
            .compatible
            .as_ref()
            .map(|k| public(k, true))
            .transpose()?
            .unwrap_or_default();
        Ok(json!({"type":"ssh","key":main,"compatiblePublicKey":other,"accepted":true}))
    }
}

const UNKNOWN: &str = "SSH-Schlüssel nicht verfügbar.";
const MANAGED: &str = "native-ssh/";
fn fingerprint(key: &str) -> Result<String> {
    let out = keygen(
        &["-l", "-E", "sha256", "-f", "/dev/stdin"],
        format!("{key}\n").as_bytes(),
    )
    .map_err(|_| UNKNOWN)?;
    Ok(std::str::from_utf8(&out)
        .ok()
        .and_then(|s| s.split_whitespace().nth(1))
        .ok_or(UNKNOWN)?
        .into())
}

fn set_default_name(key: &mut Value) {
    if text(key, "name").is_empty()
        && let Some(name) = key_names::from_fingerprint(text(key, "fingerprint"))
    {
        key["name"] = name.into();
    }
}

pub fn keyring(db: &Connection, owner: &str) -> Result<Value> {
    let mut keys=chat::rows(db,
        "SELECT json_set(k.data,'$.canDelete',json(CASE WHEN EXISTS(
           SELECT 1 FROM targets t WHERE t.kind IN ('machine','pool') AND t.data->>'keyId'=k.data->>'id')
           THEN 'false' ELSE 'true' END), '$.usages',json((SELECT json_group_array(json_object(
              'kind',t.kind,'name',t.data->>'name')) FROM targets t WHERE t.kind IN ('machine','pool')
              AND t.owner_id=k.owner_id AND t.data->>'keyId'=k.data->>'id')))
         FROM targets k WHERE k.kind='ssh_key_name' AND k.id LIKE 'native-ssh/%' AND k.owner_id=? ORDER BY k.created_at",[owner])?;
    for key in &mut keys {
        set_default_name(key);
    }
    let hosts = chat::rows(
        db,
        "SELECT data FROM targets WHERE kind='agent_ssh_host' AND id LIKE 'native-ssh/%' AND owner_id=? ORDER BY created_at",
        [owner],
    )?;
    Ok(json!({"sshKeys":keys,"trustedKeys":hosts}))
}

pub fn manage(store: &mut Store, user: &Value, op: &str, args: &Value) -> Result<Value> {
    let personal = args["personal"] == true;
    let owner = targets::scope(user, personal)?;
    if op == "trustHostKey" {
        let raw = text(args, "publicKey").trim();
        if raw.len() > 8192 || raw.chars().any(char::is_control) {
            return Err(UNKNOWN.into());
        }
        let mut parts = raw.split_ascii_whitespace();
        let first = parts.next().ok_or(UNKNOWN)?;
        let (marker, host) = if first == "@cert-authority" {
            ("@cert-authority ", parts.next().ok_or(UNKNOWN)?)
        } else {
            ("", first)
        };
        if !workspace::valid_alias(host) {
            return Err("Host und öffentlichen Schlüssel im OpenSSH-Format eingeben.".into());
        }
        let algorithm = parts
            .next()
            .filter(|s| {
                matches!(
                    *s,
                    "ssh-ed25519"
                        | "ssh-rsa"
                        | "ssh-mldsa44-ed25519"
                        | "ecdsa-sha2-nistp256"
                        | "ecdsa-sha2-nistp384"
                        | "ecdsa-sha2-nistp521"
                )
            })
            .ok_or(UNKNOWN)?;
        let key = format!("{} {}", algorithm, parts.next().ok_or(UNKNOWN)?);
        let fp = fingerprint(&key)?;
        let line = format!("{marker}{host} {key}");
        let id = format!(
            "{MANAGED}{}",
            accounts::digest(&json!([owner, line]).to_string())
        );
        match text(args, "trust") {
            "trust" => {
                let data = json!({"name":host,"ownerId":owner,"publicKey":line,"fingerprint":fp});
                store.db.execute("INSERT INTO targets(kind,id,data) VALUES ('agent_ssh_host',?,?) ON CONFLICT DO NOTHING",params![id,data])?;
            }
            "distrust" => {
                store.db.execute(
                    "DELETE FROM targets WHERE kind='agent_ssh_host' AND id=? AND owner_id=?",
                    params![id, owner],
                )?;
            }
            _ => return Err(UNKNOWN.into()),
        }
        return Ok(json!(true));
    }
    use zentrale_engine::storage::credentials::Resource;
    let key_id = if op == "generateSSHKey" {
        (u64::from_be_bytes(random()?) >> 12) + 1
    } else {
        args["id"].as_u64().ok_or(UNKNOWN)?
    };
    let name = format!("{MANAGED}{key_id}");
    let created = timestamp(&store.db)?;
    if op == "generateSSHKey" {
        let compat = args["compatibility"] == true;
        let secret = generate(compat)?;
        let key = public(&secret, compat)?;
        let mut meta = json!({"ownerId":owner,"id":key_id,"publicKey":key,"fingerprint":fingerprint(&key)?,"canDelete":true});
        if store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM targets WHERE kind='ssh_key_name' AND id=?)",
            [&name],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(Error::Internal);
        }
        store
            .change(
                &name,
                Some(&secret),
                Resource {
                    kind: "ssh_key_name",
                    id: &name,
                    parent: "",
                    data: &meta.to_string(),
                    created: &created,
                },
            )
            .map_err(|_| Error::Internal)?;
        set_default_name(&mut meta);
        return Ok(meta);
    }
    let ring = keyring(&store.db, owner)?;
    let key = ring["sshKeys"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["id"] == key_id)
        .ok_or(UNKNOWN)?;
    match op {
        "deleteSSHKey" if key["canDelete"] == true => {
            store
                .change(
                    &name,
                    None,
                    Resource {
                        kind: "ssh_key_name",
                        id: &name,
                        parent: "",
                        data: "",
                        created: &created,
                    },
                )
                .map_err(|_| Error::Internal)?;
        }
        "renameSSHKey" => {
            let title = config::display_name(text(args, "name")).ok_or("Ungültiger Name")?;
            store.db.execute("UPDATE targets SET data=json_set(data,'$.name',?) WHERE kind='ssh_key_name' AND id=? AND owner_id=?",params![title,name,owner])?;
        }
        _ => return Err(UNKNOWN.into()),
    }
    Ok(json!(true))
}

pub fn machine_key(
    store: &mut Store,
    owner: &str,
    key: u64,
    purpose: &str,
    target: &str,
) -> Result<Secret> {
    let name = format!("{MANAGED}{key}");
    if store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM targets WHERE owner_id=? AND kind='ssh_key_name' AND id=?)",
        params![owner, name],
        |r| r.get::<_, bool>(0),
    )? {
        return store
            .read(&name)
            .map_err(|_| Error::Internal)?
            .map(Zeroizing::new)
            .ok_or(UNKNOWN.into());
    }
    if !target.is_empty() {
        let legacy_id = i64::try_from(key).map_err(|_| UNKNOWN)?;
        let legacy = store
            .db
            .query_row(
                "SELECT k.x509_data FROM private_ssh_keys k
             LEFT JOIN personal_ssh_keys p ON p.key_id=k.id
             WHERE k.id=? AND k.purpose=? AND k.purpose_id=?
               AND coalesce(p.owner_id,'')=? AND k.x509_data IS NOT NULL",
                params![legacy_id, purpose, target, owner],
                |r| r.get::<_, Vec<u8>>(0).map(Zeroizing::new),
            )
            .optional()?;
        if let Some(der) = legacy {
            return offline_secret(
                Command::new("/usr/bin/openssl"),
                &["pkey", "-inform", "DER", "-passin", "pass:"],
                &der,
            )
            .map_err(|_| "OpenSSH konnte den importierten Maschinenschlüssel nicht lesen.".into());
        }
    }
    Err(UNKNOWN.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_key_metadata_names_unnamed_keys_and_keeps_custom_names() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::database::prepare(&dir.path().join("keys.sqlite")).unwrap();
        let fingerprint = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        for (id, name) in [(1, None), (2, Some("Jump host"))] {
            db.execute(
                "INSERT INTO targets(kind,id,data) VALUES ('ssh_key_name',?,?)",
                (
                    format!("{MANAGED}{id}"),
                    json!({"id":id,"ownerId":"owner","fingerprint":fingerprint,"name":name}),
                ),
            )
            .unwrap();
        }
        let ring = keyring(&db, "owner").unwrap();
        let keys = ring["sshKeys"].as_array().unwrap();
        for (id, name) in [(1, "mistybrook57"), (2, "Jump host")] {
            let key = keys.iter().find(|key| key["id"] == id).unwrap();
            assert_eq!(key["name"], name);
        }
    }
}
