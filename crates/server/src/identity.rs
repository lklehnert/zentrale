//! OpenSSH is responsible for both key generation and deriving public keys.
//! The service only ever returns a validated public line to the browser.
use super::*;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::process::{Command, Stdio};

type Secret = Zeroizing<Vec<u8>>;

fn keygen(args: &[&str], input: &[u8]) -> io::Result<Secret> {
    let program =
        env::var_os("ZENTRALE_SSH_KEYGEN").unwrap_or_else(|| "/usr/bin/ssh-keygen".into());
    let mut child = Command::new(program)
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
        return Err(io::Error::other("OpenSSH failed"));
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
        let get = |store: &mut Store, bytes: &[u8]| {
            store
                .agent_key(agent, compat, bytes)
                .map(|v| v.map(Zeroizing::new))
                .map_err(|_| Error::Internal)
        };
        let secret = match get(store, &[])? {
            Some(saved) => saved,
            None if compat && !compatible => return Ok(String::new()),
            None if lifecycle::imported(&a) => return Err(chat::GONE.into()),
            None => get(store, &generate(compat)?)?.ok_or(chat::GONE)?,
        };
        public(&secret, compat)
    };
    Ok(json!({"publicKey":load(false)?,"compatiblePublicKey":load(true)?,"canEdit":true}))
}

#[derive(Default)]
pub struct Temporary {
    main: Option<Secret>,
    compatible: Option<Secret>,
}

impl Temporary {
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
