-- The normal page is a bounded backwards seek. Normalize the cursor,
-- terminal goals and exceptional import timestamps only. Keep nanoseconds
-- outside strftime so equal milliseconds still sort by the full instant.
WITH raw(id,resource,goal,instant,cursor) AS (
    SELECT id,id,0,created_at,1 FROM transcript
      WHERE kind='message' AND parent_id=:agent AND :before<>'' AND id=:before
    UNION ALL
    SELECT id,id,0,created_at,0 FROM transcript INDEXED BY transcript_offsets
      WHERE kind='message' AND parent_id=:agent AND NOT @utc@
        AND @wanted@
    UNION ALL
    SELECT 'goal:'||id,id,1,data->>'updatedAt',0 FROM transcript
      WHERE kind='goal_history' AND parent_id=:agent
        AND (:prompts=0 OR 'goal:'||id=:before)
        AND data->>'status' IN ('complete','cancelled','superseded')
), split AS (
    SELECT *,substr(instant,CASE WHEN substr(instant,20,1)='.' THEN 21 ELSE 20 END) AS tail FROM raw
), normalized AS MATERIALIZED (
    SELECT id,resource,goal,cursor,
        strftime('%Y-%m-%d %H:%M:%S',substr(instant,1,19)||ltrim(tail,'0123456789')) || '.' ||
        substr(substr(tail,1,length(tail)-length(ltrim(tail,'0123456789')))||'000000000',1,9)||'+00:00' AS stamp
    FROM split
), anchor AS MATERIALIZED (
    SELECT stamp FROM normalized WHERE id=:before AND (cursor OR goal)
    ORDER BY cursor DESC LIMIT 1
), recent AS (
    SELECT id,id AS resource,0 AS goal,created_at AS stamp
    FROM transcript INDEXED BY transcript_page
    WHERE kind='message' AND parent_id=:agent AND @utc@ AND @wanted@
      AND (created_at,id)<(CASE WHEN :before='' THEN 'Z' ELSE (SELECT stamp FROM anchor) END,:before)
    ORDER BY created_at DESC,id DESC LIMIT :limit
), page AS MATERIALIZED (
    SELECT * FROM recent
    UNION ALL
    SELECT id,resource,goal,stamp FROM normalized
      WHERE NOT cursor AND (:prompts=0 OR NOT goal)
        AND (:before='' OR (stamp,id)<((SELECT stamp FROM anchor),:before))
    ORDER BY stamp DESC,id DESC LIMIT :limit
)
SELECT p.id, CASE WHEN p.goal THEN r.data ELSE (@projection@) END,p.goal
-- Visit at most :limit primary keys even before ANALYZE provides statistics.
FROM page p CROSS JOIN transcript r ON r.kind=CASE WHEN p.goal THEN 'goal_history' ELSE 'message' END
  AND r.id=p.resource
ORDER BY p.stamp DESC,p.id DESC
