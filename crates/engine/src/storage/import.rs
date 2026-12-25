//! Frozen source layouts, in foreign-key order. An upgrade of the live schema
//! must never change which columns an older installation is required to have.
use super::{archive_accounts, DOMAINS};
use serde::Serialize;

// Only the standalone DuckDB reader needs a serialized plan.
#[derive(Serialize)]
pub struct Plan {
    pub tables: Vec<Table>,
    pub prepare: &'static str,
    pub validate: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub finish: String,
}

#[derive(Serialize)]
pub struct Table {
    pub name: &'static str,
    pub target: &'static str,
    pub sql: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub check: String,
    parameters: String,
    width: usize,
}

const LEGACY: &[(&str, &str, &str, bool)] = &[
    ("private_ssh_keys", "", "id,x509_data,purpose,purpose_id", true),
    ("known_ssh_keys", "", "x509_data", true),
    ("personal_ssh_keys", "", "key_id,owner_id", false),
    ("ssh_key_rotations", "", "key_id,replacement,old_public,routes", false),
    ("personal_known_ssh_keys", "", "owner_id,x509_data", false),
    ("settings", "", "name,value", true),
    ("credential_records", "", "name,ciphertext", true),
    ("sessions", "legacy_sessions", "token_hash,expires_at", true),
    ("users", "", "id,username,name,role,disabled,can_create_projects,monthly_token_limit,monthly_cost_limit,password_hash,oidc_issuer,oidc_subject", false),
    ("user_sessions", "account_sessions", "token_hash,user_id,expires_at", false),
    ("short_chat_memory", "account_memory", "user_id,enabled,revision,entries", false),
    ("attachment_blobs", "attachments", "agent_id,project_id,id,metadata,bytes", true),
    ("short_chat_documents", "documents", "id,name,bytes,size,created_at", false),
    ("short_chat_reference_sections", "document_search", "document_id,section,page,text,title", false),
    ("events", "", "id,type,agent_id,data,created_at", true),
    ("resources", "", "kind,id,parent_id,data,created_at", true),
];

// Compare by rowid, including FTS document numbers. No materialization or
// sorting of the full history and no transfer of attachment bytes to the host.
fn sqlite(src: &'static str, dst: &'static str, columns: &str, filter: &str) -> Table {
    let columns = columns.replace(",can_create_projects", "");
    let checks = columns
        .split(',')
        .map(|c| format!(" AND d.{c} IS s.{c} COLLATE BINARY"))
        .collect::<String>();
    let from = format!("FROM prior.{src} AS s");
    Table {
        name:src,target:dst,parameters:String::new(),width:0,
        sql:format!("INSERT INTO main.{dst}(rowid,{columns}) SELECT rowid,{columns} {from} {filter}"),
        check:format!("SELECT count(*),count(d.rowid) {from} LEFT JOIN main.{dst} AS d ON d.rowid=s.rowid{checks} {filter}")
    }
}

pub fn plan(is_sqlite: bool) -> Plan {
    let mut expected = Vec::new();
    let mut tables = Vec::new();
    for &(name, target, columns, duck) in LEGACY {
        let target = if target.is_empty() { name } else { target };
        let fields = columns.replace(',', "','");
        if !is_sqlite {
            if !duck {
                continue;
            }
            expected.push(format!("('{name}','BASE TABLE',['{fields}'])"));
            let select: Vec<_> = columns
                .split(',')
                .map(|c| match c {
                    "data" | "metadata" => format!("CAST({c} AS VARCHAR)"),
                    _ => c.to_owned(),
                })
                .collect();
            tables.push(Table {
                name,
                target,
                check: String::new(),
                sql: format!("SELECT {} FROM {name}", select.join(",")),
                parameters: format!("({columns}) VALUES ({})", vec!["?"; select.len()].join(",")),
                width: select.len(),
            });
            continue;
        }
        let kind = if target == "document_search" {
            "virtual"
        } else {
            "table"
        };
        expected.push(format!("('{name}','{kind}',json_array('{fields}'))"));
        if name != "resources" {
            tables.push(sqlite(name, target, columns, ""));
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
            ));
        }
    }
    let catalog = if is_sqlite {
        "SELECT t.name,t.type,(SELECT json_group_array(c.name ORDER BY c.cid)
            FROM pragma_table_xinfo(t.name,'prior') c WHERE c.hidden<>1)
         FROM pragma_table_list t WHERE t.schema='prior' AND t.type<>'shadow' AND t.name NOT GLOB 'sqlite_*'"
    } else {
        "SELECT CASE WHEN t.table_schema='main' THEN t.table_name END,t.table_type,
                list(c.column_name ORDER BY c.ordinal_position)
         FROM information_schema.tables t JOIN information_schema.columns c
         USING(table_catalog,table_schema,table_name)
         WHERE t.table_catalog=current_database() GROUP BY t.table_schema,t.table_name,t.table_type"
    };
    Plan{tables,
        prepare:"CREATE TABLE legacy_sessions(token_hash TEXT PRIMARY KEY, expires_at TIMESTAMP NOT NULL)",
        validate:format!("WITH expected(name,kind,cols) AS (VALUES {}),actual(name,kind,cols) AS ({catalog})
            SELECT (SELECT count(*) FROM actual)={} AND count(*)={} FROM actual JOIN expected USING(name,kind,cols)",
            expected.join(","),expected.len(),expected.len()),
        finish:if is_sqlite { archive_accounts("prior") + "
            DELETE FROM main.sqlite_sequence WHERE name IN ('events','private_ssh_keys');
            INSERT INTO main.sqlite_sequence(name,seq) SELECT name,seq FROM prior.sqlite_sequence
            WHERE name IN ('events','private_ssh_keys');" }else{String::new()}
    }
}
