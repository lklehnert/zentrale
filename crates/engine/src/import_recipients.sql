CREATE TEMP TABLE conversation_recipients (
    group_id TEXT NOT NULL CHECK(group_id<>''),
    user_id TEXT NOT NULL CHECK(user_id<>''),
    permission TEXT NOT NULL CHECK(permission IN ('reader','editor')),
    PRIMARY KEY(group_id,user_id)
) STRICT, WITHOUT ROWID;

-- Import once. Refuse an unreadable access list instead of guessing who
-- could write. Owners need no invitation. Archive dormant invitations.
CREATE TEMP TABLE valid_lists(ok INTEGER NOT NULL CHECK(ok=1));
INSERT INTO valid_lists SELECT
    coalesce(json_type(data,'$.memberIds'),'null') IN ('array','null')
    AND coalesce(json_type(data,'$.readOnlyMemberIds'),'null') IN ('array','null')
    AND NOT EXISTS(SELECT 1 FROM json_each(data,'$.memberIds') WHERE type NOT IN ('text','null'))
    AND NOT EXISTS(SELECT 1 FROM json_each(data,'$.readOnlyMemberIds') WHERE type NOT IN ('text','null'))
FROM shared_workspaces WHERE kind IN ('project','project_deletion');
DROP TABLE valid_lists;

INSERT INTO conversation_recipients
SELECT DISTINCT p.id,m.value,
    CASE WHEN EXISTS(SELECT 1 FROM json_each(p.data,'$.readOnlyMemberIds') r
                    WHERE r.value=m.value) THEN 'reader' ELSE 'editor' END
FROM shared_workspaces p JOIN json_each(p.data,'$.memberIds') m
WHERE p.kind IN ('project','project_deletion') AND m.type='text' AND m.value<>'';
UPDATE shared_workspaces
SET data=json_remove(data,'$.memberIds','$.readOnlyMemberIds')
WHERE kind IN ('project','project_deletion') AND
    (json_type(data,'$.memberIds') IS NOT NULL OR json_type(data,'$.readOnlyMemberIds') IS NOT NULL);
