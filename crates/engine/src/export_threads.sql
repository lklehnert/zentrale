-- Walk through visible edges only. Each child has one parent, so rejecting
-- a return to the root also terminates malformed cycles. Keep siblings in
-- insertion order and never expose unrelated threads in the same workspace.
WITH RECURSIVE visible AS MATERIALIZED (
    SELECT id, title, role, data->>'parentId' AS parent,
           row_number() OVER (ORDER BY created_at,id) AS slot
    FROM authorized_conversations
    WHERE user_id=?1 AND parent_id=?2 AND (?2<>'' OR id=?3)
), tree(id,parent,position) AS (
    SELECT id,'','' FROM visible WHERE id=?3
    UNION ALL
    SELECT v.id,v.parent,t.position||printf('/%016x',v.slot)
    FROM tree t JOIN visible v ON v.parent=t.id WHERE v.id<>?3
)
SELECT json_object('id',t.id,'parentId',t.parent,'name',v.title,'role',v.role)
FROM tree t JOIN visible v ON t.id=v.id ORDER BY t.position;
