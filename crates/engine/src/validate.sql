-- SQLite supplies the reference definitions from a fresh in-memory schema.
-- Never use CREATE IF NOT EXISTS to silently replace a lost table. Older
-- migrations rebuild the derived views, triggers and grant indexes.
WITH required AS MATERIALIZED (
    SELECT value->>0 AS kind, value->>1 AS name, value->>2 AS ddl
    FROM json_each(?1)
    WHERE (?2=?3 OR value->>0='table')
      -- The account table is checked against the exact new definition
      -- after dropping the retired column, before committing the upgrade.
      AND (?2>=9 OR value->>1<>'users')
      AND (?2>=6 OR value->>1<>'conversation_recipients')
      AND (?2>=5 OR value->>1<>'conversation_grants')
      AND (?2>=4 OR value->>1<>'conversation_defaults')
)
SELECT r.name FROM required r
WHERE NOT EXISTS (SELECT 1 FROM sqlite_schema s
    WHERE s.name=r.name AND s.type=r.kind AND
        (s.sql=r.ddl OR (r.kind='table'
          AND s.sql NOT LIKE 'CREATE VIRTUAL TABLE%' AND r.ddl NOT LIKE 'CREATE VIRTUAL TABLE%'
          AND substr(s.sql,instr(s.sql,'('))=substr(r.ddl,instr(r.ddl,'(')))))
UNION ALL
SELECT 'conversation_grants' WHERE ?2 IN (3,4) AND (
    NOT EXISTS (SELECT 1 FROM sqlite_schema WHERE name='conversation_grants' AND type='table')
    OR (SELECT count(*) FROM pragma_table_info('conversation_grants')
        WHERE name IN ('conversation_id','user_id','workspace_id','permission'))<>4)
LIMIT 1
