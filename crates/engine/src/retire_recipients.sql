-- Archive invitations without replaying them. v8 and v9 may also have
-- an older archive, so store their remaining rows under a separate name.
INSERT INTO imported_settings(name,value)
SELECT CASE WHEN EXISTS (SELECT 1 FROM imported_settings WHERE name='historical-recipients')
            THEN 'retired-recipients' ELSE 'historical-recipients' END,
       json_group_array(json_array(group_id,user_id,permission))
FROM conversation_recipients HAVING count(*)>0;
DROP TABLE conversation_recipients;
