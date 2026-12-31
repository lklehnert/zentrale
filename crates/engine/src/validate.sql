-- SQLite supplies the reference definitions from a fresh in-memory schema.
-- Never use CREATE IF NOT EXISTS to silently replace a lost table. Older
-- migrations rebuild the derived views, triggers and grant indexes.
WITH required AS MATERIALIZED (
    SELECT value->>0 AS kind, value->>1 AS name, value->>2 AS ddl
    FROM json_each(?1)
    WHERE (?2=?3 OR value->>0='table')
      -- The account table is checked against the exact new definition
      -- after dropping the retired column, before committing the upgrade.
      AND (?2>=14 OR value->>1<>'usage_daily')
      AND (?2>=12 OR value->>1 NOT IN ('conversation_policy','released_models'))
      AND (?2>=11 OR value->>1 NOT IN ('discovered_models','model_estimates'))
      AND (?2>=9 OR value->>1<>'users')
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
SELECT 'legacy_sessions' WHERE ?2 BETWEEN 2 AND 12 AND (
    NOT EXISTS (SELECT 1 FROM sqlite_schema WHERE name='legacy_sessions' AND type='table')
    OR (SELECT json_group_array(name ORDER BY cid) FROM pragma_table_xinfo('legacy_sessions'))
        IS NOT json_array('token_hash','expires_at'))
UNION ALL
SELECT 'model_policies' WHERE ?2 BETWEEN 2 AND 11 AND (
    (SELECT group_concat(name,',') FROM pragma_table_info('model_policies'))
        IS NOT 'scope,configured,defaults'
    OR (SELECT group_concat(name,',') FROM pragma_table_info('model_releases'))
        IS NOT 'scope,position,provider_id,model_id,default_effort')
UNION ALL
SELECT 'conversation_grants' WHERE ?2 IN (3,4) AND (
    NOT EXISTS (SELECT 1 FROM sqlite_schema WHERE name='conversation_grants' AND type='table')
    OR (SELECT count(*) FROM pragma_table_info('conversation_grants')
        WHERE name IN ('conversation_id','user_id','workspace_id','permission'))<>4)
UNION ALL
SELECT 'conversation_recipients' WHERE ?2 BETWEEN 6 AND 9 AND (
    NOT EXISTS (SELECT 1 FROM sqlite_schema WHERE name='conversation_recipients' AND type='table')
    OR (SELECT group_concat(name,',') FROM pragma_table_info('conversation_recipients'))
        IS NOT 'group_id,user_id,permission'
    OR (SELECT group_concat(pk,',') FROM pragma_table_info('conversation_recipients'))
        IS NOT '1,2,0')
LIMIT 1
