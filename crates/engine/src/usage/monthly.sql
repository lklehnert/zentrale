-- The caller needs two scalars across all providers, including personal
-- ones. A report would also decode other users and group every model/day.
SELECT coalesce(sum(CAST(data->>'inputTokens' AS INTEGER)),0)
       +coalesce(sum(CAST(data->>'outputTokens' AS INTEGER)),0),
       coalesce(sum(CAST(data->>'realCost' AS REAL)) FILTER(WHERE data->>'costKnown'),0)
FROM attributed WHERE user_id=:user_filter
