//! Public reads and session checks never select passwords or OIDC subjects.
macro_rules! public {
    () => {
        "id,username,name,role,disabled,monthly_token_limit,monthly_cost_limit"
    };
}
macro_rules! account {
    () => {
        concat!(public!(), ",password_hash,oidc_issuer,oidc_subject")
    };
}
macro_rules! admin {
    () => { "EXISTS(SELECT 1 FROM users WHERE id=?11 AND role='admin' AND disabled=0 AND oidc_issuer=?9)" };
}

pub const HAS_USERS: &str = "SELECT EXISTS(SELECT 1 FROM users)";
pub const LIST: &str = concat!("SELECT ", public!(), " FROM users ORDER BY username");
pub const PASSWORD: &str = concat!(
    "SELECT ",
    account!(),
    " FROM users WHERE username=? AND password_hash<>''"
);
pub const OIDC: &str = concat!(
    "SELECT ",
    account!(),
    " FROM users WHERE oidc_issuer=? AND oidc_subject=? AND oidc_issuer<>''"
);
pub const FIRST: &str = concat!(
    "INSERT INTO users(",
    account!(),
    ")
    SELECT ?,?,?,?,?,?,?,?,?,? WHERE NOT EXISTS(SELECT 1 FROM users) RETURNING id"
);
pub const INSERT: &str = concat!(
    "INSERT INTO users(",
    account!(),
    ")
    SELECT ?,?,?,?,?,?,?,?,?,? WHERE ",
    admin!(),
    " RETURNING id"
);
// Pick the preferred username atomically. Identity comes only from the
// verified issuer and subject, including on concurrent first logins.
pub const REGISTER: &str = concat!(
    "INSERT INTO users(",
    account!(),
    ")
    SELECT ?1,coalesce((SELECT ?11 WHERE ?11<>'' AND NOT EXISTS(
        SELECT 1 FROM users WHERE username=?11)),?2),?3,?4,?5,?6,?7,?8,?9,?10
    WHERE EXISTS(SELECT 1 FROM users WHERE id=?12 AND oidc_issuer=?9 AND oidc_issuer<>'')
    ON CONFLICT(oidc_issuer,oidc_subject) WHERE oidc_issuer<>'' DO NOTHING"
);
// Never replay an earlier credential snapshot when changing a profile.
pub const UPDATE: &str = concat!(
    "UPDATE users SET name=?3,role=?4,disabled=?5,monthly_token_limit=?6,
    monthly_cost_limit=?7,password_hash=coalesce(nullif(?8,''),password_hash)
    WHERE id=?1 AND username=?2 COLLATE BINARY AND oidc_issuer=?9 AND ?10='' AND ",
    admin!(),
    " RETURNING id"
);
pub const EXPIRE: &str =
    "DELETE FROM account_sessions WHERE julianday(expires_at)<=julianday('now')";
pub const ISSUE: &str =
    "INSERT INTO account_sessions SELECT ?1,id,?3 FROM users WHERE id=?2 AND disabled=0
    AND password_hash=?4 AND oidc_issuer=?5 AND oidc_subject=?6 RETURNING user_id";
pub const SESSION: &str = concat!(
    "SELECT ",
    public!(),
    " FROM active_sessions WHERE token_hash=? AND oidc_issuer=? AND id=?"
);
pub const LOGOUT: &str = "DELETE FROM account_sessions WHERE token_hash=?";
