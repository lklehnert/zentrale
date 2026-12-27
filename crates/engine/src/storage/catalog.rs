//! Model lookups use the same release policy for search and validation.
pub const PUBLISH: &str = "INSERT INTO discovered_models(provider_id,model_id,data)
    SELECT ?1,value->>'id',value FROM json_each(?2) WHERE true
    ON CONFLICT(provider_id,model_id) DO UPDATE SET data=excluded.data";
pub const READY: &str =
    "UPDATE model_catalog SET data=json_set(data,'$.catalogStatus','ready','$.catalogError','',
    '$.modelCount',(SELECT count(*) FROM discovered_models WHERE provider_id=?1))
    WHERE kind='provider' AND id=?1";
pub const DESCRIBE: &str = concat!(
    include_str!("../catalog.sql"),
    "\n",
    include_str!("../describe_models.sql")
);

macro_rules! restricted {
    ($requested:literal, $result:literal) => {
        concat!(
            include_str!("../catalog.sql"),
            "\n, requested(provider_id,model_id,position,choice) AS MATERIALIZED (",
            $requested,
            ")\n",
            include_str!("../restrictions.sql"),
            "\n",
            include_str!($result)
        )
    };
}

pub const SEARCH: &str = restricted!("VALUES(?1,NULL,0,NULL)", "../search_models.sql");
pub const RELEASES: &str = concat!(
    "SELECT json_group_array(json(checked)) FROM (",
    restricted!(
        "SELECT value->>'providerId',value->>'modelId',key,value FROM json_each(?1)",
        "../choice.sql"
    ),
    ")"
);
