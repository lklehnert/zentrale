INSERT INTO usage_daily
SELECT day, provider_id, model_id, user_id, project_id, purpose,
    sum(input_tokens), sum(cached_tokens), sum(max(input_tokens-cached_tokens,0)),
    sum(output_tokens), sum(writes), sum(long_writes), sum(real_cost), sum(fictional_cost),
    sum(unknown_prices), sum(estimates), sum(unknown_tokens), sum(unknown_reads), sum(unknown_writes), count(*)
FROM usage_facts WHERE @rows@
GROUP BY day, provider_id, model_id, user_id, project_id, purpose
ON CONFLICT DO UPDATE SET
    input_tokens=input_tokens @op@ excluded.input_tokens, cached_tokens=cached_tokens @op@ excluded.cached_tokens,
    uncached_tokens=uncached_tokens @op@ excluded.uncached_tokens, output_tokens=output_tokens @op@ excluded.output_tokens,
    writes=writes @op@ excluded.writes, long_writes=long_writes @op@ excluded.long_writes,
    real_cost=real_cost @op@ excluded.real_cost, fictional_cost=fictional_cost @op@ excluded.fictional_cost,
    unknown_prices=unknown_prices @op@ excluded.unknown_prices, estimates=estimates @op@ excluded.estimates,
    unknown_tokens=unknown_tokens @op@ excluded.unknown_tokens, unknown_reads=unknown_reads @op@ excluded.unknown_reads,
    unknown_writes=unknown_writes @op@ excluded.unknown_writes, requests=requests @op@ excluded.requests;
