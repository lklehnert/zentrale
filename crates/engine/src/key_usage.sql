-- One usage per purpose, owner and workspace. Sources take precedence over a
-- pending binding for the same repository. A detached binding still owns its
-- key until the forge confirms revocation.
-- A spelling variant or a malformed ID must not hide a reference from a
-- deletion check. Reject ambiguous records instead of coercing a key number.
WITH resources AS (
    SELECT kind,id,data,CASE WHEN json_type(data)='object'
        AND coalesce(json_type(data,'$.keyId'),'null') IN ('integer','null')
        AND (SELECT count(*) FROM json_each(data) WHERE lower(key)='keyid')=(json_type(data,'$.keyId') IS NOT NULL)
        AND (kind<>'pool' OR (
            coalesce(json_type(data,'$.machines'),'null') IN ('array','null')
            AND (SELECT count(*) FROM json_each(data) WHERE lower(key)='machines')=(json_type(data,'$.machines') IS NOT NULL)
        ))
        THEN coalesce(data->>'keyId',0) ELSE json('invalid key reference') END AS key_id
    FROM targets WHERE kind IN ('machine','pool','source','repository_binding')
), refs(key_id,kind,id,name,workspace,priority) AS (
    SELECT key_id,kind,id,data->>'name','',''
    FROM resources WHERE kind IN ('machine','pool')
    UNION ALL
    SELECT CASE WHEN m.type='object'
           AND coalesce(json_type(m.value,'$.keyId'),'null') IN ('integer','null')
           AND (SELECT count(*) FROM json_each(m.value) WHERE lower(key)='keyid')=(json_type(m.value,'$.keyId') IS NOT NULL)
           THEN nullif(m.value->>'keyId',p.key_id) ELSE json('invalid member reference') END,
           'machine',p.id||'/'||coalesce(m.value->>'id',''),
           coalesce(p.data->>'name','')||' / '||coalesce(m.value->>'name',''),'',''
    FROM resources p JOIN json_each(p.data,'$.machines') m
    WHERE p.kind='pool' AND m.type<>'null'
    UNION ALL
    SELECT key_id,'repository',id,data->>'fullName',coalesce(data->>'projectId',''),''
    FROM resources WHERE kind='repository_binding'
    UNION ALL
    SELECT key_id,CASE WHEN coalesce(data->>'bindingId','')='' THEN 'source' ELSE 'repository' END,
           coalesce(nullif(data->>'bindingId',''),id),
           coalesce(nullif(data->>'repositoryName',''),data->>'name'),
           coalesce(data->>'projectId',''),'source:'||id
    FROM resources WHERE kind='source'
), ranked AS (
    SELECT *,row_number() OVER (
        PARTITION BY key_id,kind,id,workspace ORDER BY priority DESC
    ) AS position FROM refs WHERE key_id>0
), usage AS (
    SELECT key_id,json_group_array(json_object(
        'kind',kind,'id',id,'name',name,'projectId',workspace
    ) ORDER BY kind,id,workspace) AS uses
    FROM ranked WHERE position=1 GROUP BY key_id
)
