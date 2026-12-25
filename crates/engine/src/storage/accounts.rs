//! Public reads and session checks never select passwords or OIDC subjects.
use serde_json::{json, Value};

const USER: &str = "id,username,name,role,disabled,monthly_token_limit,monthly_cost_limit";

pub fn queries() -> Value {
    let columns = format!("{USER},password_hash,oidc_issuer,oidc_subject");
    let account = |predicate: &str| format!("SELECT {columns} FROM users WHERE {predicate}");
    let insert = format!("INSERT INTO users({columns})");
    let admin = "EXISTS(SELECT 1 FROM users WHERE id=?11 AND role='admin' AND disabled=0 AND oidc_issuer=?9)";
    json!({
        "byId":account("id=?"),
        "byName":account("username=?"),
        "password":account("username=? AND password_hash<>''"),
        "oidc":account("oidc_issuer=? AND oidc_subject=? AND oidc_issuer<>''"),
        "list":format!("SELECT {USER} FROM users ORDER BY username"),
        "hasUsers":"SELECT EXISTS(SELECT 1 FROM users)",
        "chatOwner":format!("SELECT {USER} FROM users WHERE disabled=0 AND id=(
            SELECT user_id FROM authorized_conversations
            WHERE id=? AND parent_id='' AND permission='owner' AND owner_id=user_id)"),
        "first":format!("{insert} SELECT ?,?,?,?,?,?,?,?,?,? WHERE NOT EXISTS(SELECT 1 FROM users) RETURNING id"),
        "insert":format!("{insert} SELECT ?,?,?,?,?,?,?,?,?,? WHERE {admin} RETURNING id"),
        // Pick the preferred username atomically. Identity comes only from the
        // verified issuer and subject, including on concurrent first logins.
        "register":format!("{insert}
            SELECT ?1,coalesce((SELECT ?11 WHERE ?11<>'' AND NOT EXISTS(
                SELECT 1 FROM users WHERE username=?11)),?2),?3,?4,?5,?6,?7,?8,?9,?10
            WHERE EXISTS(SELECT 1 FROM users WHERE id=?12 AND oidc_issuer=?9 AND oidc_issuer<>'')
            ON CONFLICT(oidc_issuer,oidc_subject) WHERE oidc_issuer<>'' DO NOTHING"),
        // Never replay an earlier credential snapshot when changing a profile.
        "update":format!("UPDATE users SET name=?3,role=?4,disabled=?5,monthly_token_limit=?6,
                monthly_cost_limit=?7,password_hash=coalesce(nullif(?8,''),password_hash)
            WHERE id=?1 AND username=?2 COLLATE BINARY AND oidc_issuer=?9 AND ?10='' AND {admin} RETURNING id"),
        "expire":"DELETE FROM account_sessions WHERE julianday(expires_at)<=julianday('now')",
        "issue":"INSERT INTO account_sessions SELECT ?1,id,?3 FROM users WHERE id=?2 AND disabled=0
            AND password_hash=?4 AND oidc_issuer=?5 AND oidc_subject=?6 RETURNING user_id",
        "session":format!("SELECT {USER} FROM active_sessions WHERE token_hash=? AND oidc_issuer=? AND id=?"),
        "valid":"SELECT EXISTS(SELECT 1 FROM active_sessions WHERE token_hash=?)",
        "logout":"DELETE FROM account_sessions WHERE token_hash=?"
    })
}
