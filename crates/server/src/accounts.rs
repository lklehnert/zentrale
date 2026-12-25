use super::*;
use sha2::{Digest, Sha256};
use std::{net::IpAddr, sync::LazyLock, time::Instant};
use zentrale_engine::{
    password::{self, Record},
    session,
    storage::accounts::queries,
};

static SQL: LazyLock<Value> = LazyLock::new(queries);
fn sql(key: &str) -> &'static str {
    SQL[key].as_str().unwrap()
}
pub fn digest(token: &str) -> String {
    use std::fmt::Write;
    Sha256::digest(token.as_bytes())
        .iter()
        .fold(String::with_capacity(64), |mut out, b| {
            write!(&mut out, "{b:02x}").unwrap();
            out
        })
}
pub fn cookie(h: &HeaderMap) -> String {
    h.get_all(h::COOKIE)
        .iter()
        .filter_map(|s| s.to_str().ok())
        .flat_map(|s| s.split(';'))
        .find_map(|s| s.trim().strip_prefix("zentrale_session="))
        .unwrap_or_default()
        .into()
}
fn identity_key(id: &str) -> String {
    if id == "initial-admin" {
        "commit_identity".into()
    } else {
        format!("commit_identity:{id}")
    }
}
pub fn identity(db: &Connection, id: &str) -> Result<Value> {
    Ok(db
        .query_row(
            "SELECT value FROM settings WHERE name=?",
            [identity_key(id)],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_else(|| json!({"name":"","email":""})))
}
pub fn set_identity(db: &Connection, id: &str, input: &Value) -> Result<()> {
    let name = text(input, "name").trim();
    let mail = text(input, "email").trim();
    if name.is_empty()
        || name.len() > 200
        || name.chars().any(char::is_control)
        || name.contains(['<', '>'])
    {
        return Err(
            "commit name must contain 1–200 characters without line breaks or angle brackets"
                .into(),
        );
    }
    if mail.len() > 254
        || mail.chars().any(|c| c.is_control() || c.is_whitespace())
        || mail.contains(['<', '>', ',', ';'])
        || !mail.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty() && !domain.is_empty() && !domain.contains('@')
        })
    {
        return Err("commit email must be a valid email address".into());
    }
    db.execute("INSERT INTO settings(name,value) VALUES(?,?) ON CONFLICT(name) DO UPDATE SET value=excluded.value",
        params![identity_key(id),json!({"name":name,"email":mail})])?;
    Ok(())
}
pub fn bootstrap(db: &Connection, issuer: &str) -> database::Result<()> {
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM users WHERE oidc_issuer<>?)",
        [issuer],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(
            "the configured authentication mode or issuer does not match these accounts".into(),
        );
    }
    if !issuer.is_empty() {
        if env::var_os("LOGIN_ARGON2ID").is_some_and(|s| !s.is_empty())
            || db.query_row(
                "SELECT EXISTS(SELECT 1 FROM settings WHERE name='login_argon2id' AND value<>'')",
                [],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err("cannot combine a password installation with OpenID Connect".into());
        }
        return Ok(());
    }
    if !db.query_row(sql("hasUsers"), [], |r| r.get::<_, bool>(0))? {
        let hash = db
            .query_row(
                "SELECT value FROM settings WHERE name='login_argon2id'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .filter(|s| !s.is_empty())
            .or_else(|| env::var("LOGIN_ARGON2ID").ok().filter(|s| !s.is_empty()));
        if let Some(hash) = hash {
            Record::parse(&hash).ok_or("invalid initial password hash")?;
            db.query_row(
                sql("first"),
                params![
                    "initial-admin",
                    "admin",
                    "admin",
                    "admin",
                    false,
                    0,
                    0,
                    hash,
                    "",
                    ""
                ],
                |_| Ok(()),
            )?;
        }
    }
    Ok(())
}
fn public(row: &rusqlite::Row) -> rusqlite::Result<Value> {
    Ok(
        json!({"id":row.get::<_,String>(0)?,"username":row.get::<_,String>(1)?,"name":row.get::<_,String>(2)?,"role":row.get::<_,String>(3)?,
        "disabled":row.get::<_,bool>(4)?,"monthlyTokenLimit":row.get::<_,i64>(5)?,"monthlyCostLimit":row.get::<_,f64>(6)?}),
    )
}
pub fn users(db: &Connection) -> Result<Vec<Value>> {
    Ok(db
        .prepare(sql("list"))?
        .query_map([], public)?
        .collect::<rusqlite::Result<_>>()?)
}
fn hash(raw: &str) -> Result<String> {
    password::hash(raw.as_bytes(), &random()?).ok_or(config::PASSWORD_ERROR.into())
}
pub fn save(db: &Connection, actor: &str, args: &Value, issuer: &str) -> Result<Value> {
    let mut profile = args["input"].clone();
    if !profile.is_object() {
        return Err("invalid user".into());
    }
    let password = text(args, "password");
    config::account(
        &mut profile,
        !issuer.is_empty(),
        text(args, "oidcSubject"),
        password.len(),
    )?;
    let create = text(&profile, "id").is_empty();
    let key = if create {
        id()?
    } else {
        text(&profile, "id").to_owned()
    };
    let hash = if password.is_empty() {
        String::new()
    } else {
        hash(password)?
    };
    let op = if create { "insert" } else { "update" };
    db.query_row(
        sql(op),
        params![
            key,
            profile["username"].as_str(),
            profile["name"].as_str(),
            profile["role"].as_str(),
            profile["disabled"] == true,
            profile["monthlyTokenLimit"].as_i64(),
            profile["monthlyCostLimit"].as_f64(),
            hash,
            issuer,
            text(args, "oidcSubject"),
            actor
        ],
        |_| Ok(()),
    )
    .map_err(|_| Error::Invalid("Konto konnte nicht gespeichert werden."))?;
    Ok(json!({"id":key}))
}
#[derive(Default)]
pub struct Limiter {
    attempts: Mutex<HashMap<IpAddr, Vec<Instant>>>,
    // At most one password workspace at a time, outside the database lock.
    verifying: Mutex<()>,
}
impl Limiter {
    fn admit(&self, ip: IpAddr) -> Result<()> {
        let mut map = self.attempts.lock().map_err(|_| Error::Internal)?;
        let recent = |t: &Instant| t.elapsed() < Duration::from_secs(60);
        if map.len() >= 10000 {
            map.retain(|_, times| times.last().is_some_and(recent))
        }
        let denied = Error::Invalid("too many login attempts; retry in one minute");
        if map.len() >= 10000 && !map.contains_key(&ip) {
            return Err(denied);
        }
        let times = map.entry(ip).or_default();
        times.retain(recent);
        if times.len() >= 10 {
            return Err(denied);
        }
        times.push(Instant::now());
        Ok(())
    }
}
impl Service {
    fn issue(
        &self,
        tx: &Connection,
        account: &str,
        hash: &str,
        subject: &str,
    ) -> Result<(String, i64)> {
        let now = now();
        let oidc = self.oidc.is_some();
        let age = session::lifetime(oidc);
        let token =
            session::issue(&self.key, &random()?, account, now, oidc).ok_or(Error::Internal)?;
        tx.execute(sql("expire"), [])?;
        let expires: String =
            tx.query_row("SELECT datetime(?,'unixepoch')", [now + age], |r| r.get(0))?;
        tx.query_row(
            sql("issue"),
            params![
                digest(&token),
                account,
                expires,
                hash,
                self.issuer(),
                subject
            ],
            |_| Ok(()),
        )
        .optional()?
        .ok_or(Error::Session)?;
        Ok((token, age))
    }

    fn session_cookie(&self, token: &str, age: i64) -> String {
        let secure = if self.origin.starts_with("https://") {
            "; Secure"
        } else {
            ""
        };
        let same = if self.oidc.is_some() { "Lax" } else { "Strict" };
        format!(
            "zentrale_session={token}; Max-Age={age}; Path=/; HttpOnly; SameSite={same}{secure}"
        )
    }

    pub fn sign_in(&self, identity: oidc::Identity) -> Result<String> {
        let issuer = self.issuer();
        if issuer.is_empty() {
            return Err(Error::Session);
        }
        let oidc::Identity {
            subject,
            username,
            name,
        } = identity;
        let mut store = self.store()?;
        let tx = store.db.transaction()?;
        let lookup = || {
            tx.query_row(sql("oidc"), [issuer, &subject], |r| r.get::<_, String>(0))
                .optional()
        };
        let account = if let Some(key) = lookup()? {
            key
        } else {
            let preferred = config::username(&username).unwrap_or_default();
            if !tx.query_row(sql("hasUsers"), [], |r| r.get::<_, bool>(0))? {
                let user = if preferred.is_empty() {
                    "admin"
                } else {
                    &preferred
                };
                let display = config::display_name(&name).unwrap_or(user);
                tx.query_row(
                    sql("first"),
                    params![
                        "initial-admin",
                        user,
                        display,
                        "admin",
                        false,
                        0,
                        0,
                        "",
                        issuer,
                        subject
                    ],
                    |_| Ok(()),
                )?;
            } else {
                let key = id()?;
                let fallback = format!("oidc-{key}");
                let display = config::display_name(&name)
                    .or_else(|| config::display_name(&username))
                    .unwrap_or(&fallback);
                tx.execute(
                    sql("register"),
                    params![
                        key,
                        fallback,
                        display,
                        "user",
                        false,
                        0,
                        0,
                        "",
                        issuer,
                        subject,
                        preferred,
                        "initial-admin"
                    ],
                )?;
            }
            lookup()?.ok_or(Error::Session)?
        };
        let (token, age) = self.issue(&tx, &account, "", &subject)?;
        tx.commit()?;
        self.changed.send_replace(());
        Ok(self.session_cookie(&token, age))
    }

    pub fn account(&self, db: &Connection, token: &str) -> Result<Option<Value>> {
        let Some(user) = session::subject(&self.key, token, now()) else {
            return Ok(None);
        };
        Ok(db
            .query_row(
                sql("session"),
                [digest(token), self.issuer().to_string(), user],
                public,
            )
            .optional()?)
    }
    pub fn authenticate(&self, ip: IpAddr, token: &str, req: Request) -> Result<Response> {
        let name = req.query.as_str();
        let args = &req.variables;
        let (token, age) = if name == "logout" {
            self.store()?.db.execute(sql("logout"), [digest(token)])?;
            (String::new(), 0)
        } else {
            if self.oidc.is_some() {
                return Err("OpenID Connect erforderlich.".into());
            }
            self.auth.admit(ip)?;
            let _slot = self.auth.verifying.lock().map_err(|_| Error::Internal)?;
            let user = config::username(text(args, "username"))?;
            let password = text(args, "password");
            let denied = Error::Invalid("invalid username or password");
            let (id, hash) = if name == "setup" {
                let hash = hash(password)?;
                ("initial-admin".to_owned(), hash)
            } else {
                let found = self
                    .store()?
                    .db
                    .query_row(sql("password"), [&user], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, String>(7)?))
                    })
                    .optional()?;
                let Some((id, hash)) = found else {
                    let _ = password::hash(b"invalid-login-attempt", &random()?);
                    return Err(denied);
                };
                if password.len() > config::MAX_PASSWORD_BYTES
                    || !Record::parse(&hash).is_some_and(|r| r.verify(password.as_bytes()))
                {
                    return Err(denied);
                }
                (id, hash)
            };
            let mut store = self.store()?;
            let tx = store.db.transaction()?;
            if name == "setup" {
                tx.query_row(
                    sql("first"),
                    params![id, user, user, "admin", false, 0, 0, hash, "", ""],
                    |_| Ok(()),
                )
                .optional()?
                .ok_or("setup is already complete")?;
                set_identity(&tx, &id, &args["identity"])?;
            }
            let (token, age) = self.issue(&tx, &id, &hash, "")?;
            tx.commit()?;
            self.auth
                .attempts
                .lock()
                .map_err(|_| Error::Internal)?
                .remove(&ip);
            (token, age)
        };
        self.changed.send_replace(());
        let cookie = self.session_cookie(&token, age);
        Ok((
            [
                (h::SET_COOKIE, cookie),
                (h::CACHE_CONTROL, "no-store".to_string()),
            ],
            Json(json!({name:true})),
        )
            .into_response())
    }
}

pub fn memory(db: &Connection, owner: &str) -> Result<Value> {
    Ok(db.query_row(
        "SELECT coalesce(m.enabled,1), coalesce(m.revision,0), coalesce(m.entries,'[]')
         FROM users u LEFT JOIN account_memory m ON m.user_id=u.id WHERE u.id=? AND NOT u.disabled",
        [owner], |r| Ok(json!({"enabled":r.get::<_,bool>(0)?, "revision":r.get::<_,i64>(1)?, "entries":r.get::<_,Value>(2)?}))
    )?)
}

pub fn edit_memory(db: &Connection, owner: &str, input: &Value) -> Result<Value> {
    use zentrale_engine::memory::{Edit, edit};
    let tx = db.unchecked_transaction()?;
    let state = memory(&tx, owner)?;
    if state["revision"] != input["revision"] {
        return Err("Die Erinnerungen haben sich geändert. Bitte neu öffnen.".into());
    }
    let edit = edit(
        &state["entries"].to_string(),
        state["enabled"] == true,
        Edit {
            action: text(input, "action"),
            id: text(input, "id"),
            text: text(input, "text"),
            now: &iso(&timestamp(&tx)?),
            new_id: &id()?,
            receipt: None,
        },
    )?;
    if edit["changed"] != true {
        return Ok(state);
    }
    tx.execute(
        "INSERT INTO account_memory(user_id,enabled,revision,entries) VALUES(?,?,1,?)
         ON CONFLICT(user_id) DO UPDATE SET enabled=excluded.enabled,revision=revision+1,entries=excluded.entries",
        params![owner,edit["enabled"]==true,edit["entries"]])?;
    let result = memory(&tx, owner)?;
    tx.commit()?;
    Ok(result)
}
