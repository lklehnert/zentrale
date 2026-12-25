-- Project one public string from self-contained shell receipts only.
-- Never send a provider envelope or the input of an unrelated tool.
CASE WHEN data->>'role'='tool' AND data->>'toolName' IN ('exec','exec_command')
    AND length(CAST(data->>'wire' AS BLOB))<=8192 AND json_valid(data->>'wire')
THEN CASE WHEN (data->>'wire')->>'name'=data->>'toolName'
    AND (data->>'wire')->>'id'=nullif(data->>'callId','')
    AND json_type(data->>'wire','$.arguments')='object'
    THEN CASE
        WHEN json_type(data->>'wire','$.arguments.command')='text' THEN (data->>'wire')->>'$.arguments.command'
        WHEN json_type(data->>'wire','$.arguments.cmd')='text' THEN (data->>'wire')->>'$.arguments.cmd'
    END
END END
