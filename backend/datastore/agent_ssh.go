package datastore

import (
	"database/sql"
	"encoding/json"
	"errors"
)

const agentSSHKeyPrefix = "agent-ssh/"

// Re-check existence in the INSERT itself. A concurrent chat deletion must
// not leave a newly generated credential or host key behind.
const activeAgent = `EXISTS(SELECT 1 FROM conversations a WHERE a.kind='agent' AND a.id=? AND (
    (coalesce(a.data->>'chatOwnerId','')='' AND EXISTS(SELECT 1 FROM shared_workspaces p WHERE p.kind='project' AND p.id=a.data->>'projectId'))
 OR (coalesce(a.data->>'chatOwnerId','')<>'' AND coalesce(a.data->>'projectId','')='' AND a.data->>'role'='main'
    AND coalesce(a.data->>'parentId','')='')))`

func (i *Instance) AgentSSHKey(agentID string, compatibility, create bool) ([]byte, error) {
	name := agentSSHKeyPrefix + agentID + "/hybrid"
	if compatibility {
		name = agentSSHKeyPrefix + agentID + "/compatible"
	}
	key, err := i.Credential(name)
	if !create || !errors.Is(err, sql.ErrNoRows) {
		return key, err
	}
	generate := generateSSHKeyData
	if compatibility {
		generate = generateCompatibleSSHKeyData
	}
	key, err = generate()
	if err != nil {
		return nil, err
	}
	box, err := i.credentialCipher()
	if err != nil {
		return nil, err
	}
	ciphertext := box.Seal(nil, nil, key, []byte("zentrale/credential/v1/"+name))
	// A concurrent first read keeps the key that was published first.
	if _, err := i.db.Exec(`INSERT INTO credential_records(name,ciphertext)
		SELECT ?,? WHERE `+activeAgent+` ON CONFLICT(name) DO NOTHING`, name, ciphertext, agentID); err != nil {
		return nil, err
	}
	return i.Credential(name)
}

// Keep any host keys supplied before automatic host-key tracking was added.
func (i *Instance) AgentSSHHostKey(agentID, host string) (string, error) {
	var key string
	err := i.readDB().QueryRow(`SELECT json_extract(data,'$.hostKey') FROM targets
		WHERE (kind='agent_ssh_host' AND id=?)
		   OR (kind='agent_ssh_target' AND parent_id=? AND substr(id,instr(id,'@')+1)=?)
		ORDER BY kind,id LIMIT 1`, agentID+"/"+host, agentID, host).Scan(&key)
	return key, err
}

func (i *Instance) RememberAgentSSHHostKey(agentID, host, key string) (string, error) {
	if err := i.saveAgentSSHHostKey(agentID, host, key, false); err != nil {
		return "", err
	}
	return i.AgentSSHHostKey(agentID, host)
}

func (i *Instance) SetAgentSSHHostKey(agentID, host, key string) error {
	if key == "" {
		_, err := i.db.Exec(`DELETE FROM targets
			WHERE (kind='agent_ssh_host' AND id=?)
			   OR (kind='agent_ssh_target' AND parent_id=? AND substr(id,instr(id,'@')+1)=?)`,
			agentID+"/"+host, agentID, host)
		return err
	}
	return i.saveAgentSSHHostKey(agentID, host, key, true)
}

func (i *Instance) saveAgentSSHHostKey(agentID, host, key string, replace bool) error {
	data, err := json.Marshal(map[string]string{"hostKey": key})
	if err != nil {
		return err
	}
	conflict := "DO NOTHING"
	if replace {
		conflict = "DO UPDATE SET data=excluded.data"
	}
	_, err = i.db.Exec(`INSERT INTO targets(kind,id,parent_id,data,created_at)
		SELECT 'agent_ssh_host',?,?,?,? WHERE `+activeAgent+`
		ON CONFLICT(kind,id) `+conflict, agentID+"/"+host, agentID, string(data), resourceCreatedAt(), agentID)
	return err
}
