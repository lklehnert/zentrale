//! Frozen source layouts, in foreign-key order. An upgrade of the live schema
//! must never change which columns an older installation is required to have.
use super::{archive_accounts, DOMAINS};

pub struct Plan {
    pub tables: Vec<Table>,
    pub prepare: &'static str,
    pub validate: String,
    pub finish: String,
}

pub struct Table {
    pub name: &'static str,
    pub target: &'static str,
    pub sql: String,
    pub check: String,
}

const LEGACY: &[(&str, &str, &str)] = &[
    ("private_ssh_keys", "", "id,x509_data,purpose,purpose_id"),
    ("known_ssh_keys", "", "x509_data"),
    ("personal_ssh_keys", "", "key_id,owner_id"),
    ("ssh_key_rotations", "", "key_id,replacement,old_public,routes"),
    ("personal_known_ssh_keys", "", "owner_id,x509_data"),
    ("settings", "", "name,value"),
    ("credential_records", "", "name,ciphertext"),
    ("sessions", "legacy_sessions", "token_hash,expires_at"),
    ("users", "", "id,username,name,role,disabled,can_create_projects,monthly_token_limit,monthly_cost_limit,password_hash,oidc_issuer,oidc_subject"),
    ("user_sessions", "account_sessions", "token_hash,user_id,expires_at"),
    ("short_chat_memory", "account_memory", "user_id,enabled,revision,entries"),
    ("attachment_blobs", "attachments", "agent_id,project_id,id,metadata,bytes"),
    ("short_chat_documents", "documents", "id,name,bytes,size,created_at"),
    ("short_chat_reference_sections", "document_search", "document_id,section,page,text,title"),
    ("events", "", "id,type,agent_id,data,created_at"),
    ("resources", "", "kind,id,parent_id,data,created_at"),
];

// Compare by rowid, including FTS document numbers. No materialization or
// sorting of the full history and no transfer of attachment bytes to the host.
fn sqlite(
    src: &'static str,
    dst: &'static str,
    columns: &str,
    filter: &str,
    compact: bool,
) -> Table {
    let columns = columns.replace(",can_create_projects", "");
    let command = include_str!("../tool_command.sql").replace("data", "s.data");
    let clean = format!(
        "CASE WHEN s.kind='message' AND json_type(s.data,'$.wire') IS NOT NULL
         THEN json_remove(json_patch(s.data,json_object('toolCommand',({command}\n))),'$.wire')
         ELSE s.data END"
    );
    let values = columns
        .split(',')
        .map(|column| {
            let value = if compact && dst == "transcript" && column == "data" {
                clean.clone()
            } else {
                format!("s.{column}")
            };
            (column, value)
        })
        .collect::<Vec<_>>();
    let projection = values
        .iter()
        .map(|(_, v)| v.as_str())
        .collect::<Vec<_>>()
        .join(",");
    let checks = values
        .iter()
        .map(|(c, v)| format!(" AND d.{c} IS ({v}) COLLATE BINARY"))
        .collect::<String>();
    let from = format!("FROM prior.{src} AS s");
    Table {
        name: src,
        target: dst,
        sql: format!("INSERT INTO main.{dst}(rowid,{columns}) SELECT rowid,{projection} {from} {filter}"),
        check: format!("SELECT count(*),count(d.rowid) {from} LEFT JOIN main.{dst} AS d ON d.rowid=s.rowid{checks} {filter}")
    }
}

pub fn plan(compact: bool) -> Plan {
    let mut expected = Vec::new();
    let mut tables = Vec::new();
    for &(name, target, columns) in LEGACY {
        let target = if target.is_empty() { name } else { target };
        let fields = columns.replace(',', "','");
        let kind = if target == "document_search" {
            "virtual"
        } else {
            "table"
        };
        expected.push(format!("('{name}','{kind}',json_array('{fields}'))"));
        if name != "resources" {
            if !compact || name != "events" {
                tables.push(sqlite(name, target, columns, "", false));
            }
            continue;
        }
        let known = DOMAINS
            .iter()
            .flat_map(|(_, k, _)| k.split_whitespace())
            .collect::<Vec<_>>()
            .join("','");
        for &(table, kinds, _) in DOMAINS {
            let filter = if kinds.is_empty() {
                format!("NOT IN ('{known}')")
            } else {
                format!("IN ('{}')", kinds.replace(' ', "','"))
            };
            tables.push(sqlite(
                name,
                table,
                columns,
                &format!("WHERE s.kind COLLATE BINARY {filter}"),
                compact,
            ));
        }
    }
    let catalog = "SELECT t.name,t.type,(SELECT json_group_array(c.name ORDER BY c.cid)
            FROM pragma_table_xinfo(t.name,'prior') c WHERE c.hidden<>1)
         FROM pragma_table_list t WHERE t.schema='prior' AND t.type<>'shadow' AND t.name NOT GLOB 'sqlite_*'";
    Plan {
        tables,
        prepare: "CREATE TABLE legacy_sessions(token_hash TEXT PRIMARY KEY, expires_at TIMESTAMP NOT NULL)",
        validate: format!("WITH expected(name,kind,cols) AS (VALUES {}),actual(name,kind,cols) AS ({catalog})
            SELECT (SELECT count(*) FROM actual)={} AND count(*)={} FROM actual JOIN expected USING(name,kind,cols)",
            expected.join(","),expected.len(),expected.len()),
        finish: archive_accounts("prior") + "
            DELETE FROM main.sqlite_sequence WHERE name IN ('events','private_ssh_keys');
            INSERT INTO main.sqlite_sequence(name,seq) SELECT name,seq FROM prior.sqlite_sequence
            WHERE name IN ('events','private_ssh_keys');"
    }
}
