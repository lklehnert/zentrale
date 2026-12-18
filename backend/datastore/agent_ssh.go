package datastore

import (
	"database/sql"
	"encoding/json"
	"errors"
)

const agentSSHKeyPrefix = "agent-ssh/"

const activeProjectAgent = `EXISTS(SELECT 1 FROM resources a JOIN resources p
	ON p.kind='project' AND p.id=json_extract(a.data,'$.projectId')
	WHERE a.kind='agent' AND a.id=? AND coalesce(json_extract(a.data,'$.chatOwnerId'),'')='')`

type AgentSSHTarget struct {
	Address       string `json:"address"`
	HostKey       string `json:"hostKey"`
	Compatibility bool   `json:"compatibility"`
}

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
		SELECT ?,? WHERE `+activeProjectAgent+` ON CONFLICT(name) DO NOTHING`, name, ciphertext, agentID); err != nil {
		return nil, err
	}
	return i.Credential(name)
}

func (i *Instance) AgentSSHTargets(agentID string) ([]AgentSSHTarget, error) {
	rows, err := i.readDB().Query(`SELECT data FROM resources
		WHERE kind='agent_ssh_target' AND parent_id=? ORDER BY id`, agentID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	targets := []AgentSSHTarget{}
	for rows.Next() {
		var data []byte
		var target AgentSSHTarget
		if err := rows.Scan(&data); err != nil {
			return nil, err
		}
		if err := json.Unmarshal(data, &target); err != nil {
			return nil, err
		}
		targets = append(targets, target)
	}
	return targets, rows.Err()
}

func (i *Instance) AgentSSHTarget(agentID, address string) (AgentSSHTarget, error) {
	var target AgentSSHTarget
	err := i.Load("agent_ssh_target", agentID+"/"+address, &target)
	return target, err
}

func (i *Instance) SaveAgentSSHTarget(agentID string, target AgentSSHTarget) error {
	data, err := json.Marshal(target)
	if err != nil {
		return err
	}
	result, err := i.db.Exec(`INSERT INTO resources(kind,id,parent_id,data,created_at)
		SELECT 'agent_ssh_target',?,?,?,? WHERE `+activeProjectAgent+`
		ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data`,
		agentID+"/"+target.Address, agentID, string(data), resourceCreatedAt(), agentID)
	if err != nil {
		return err
	}
	if count, err := result.RowsAffected(); err != nil || count == 0 {
		return errors.Join(sql.ErrNoRows, err)
	}
	return nil
}

func (i *Instance) RemoveAgentSSHTarget(agentID, address string) error {
	return i.Remove("agent_ssh_target", agentID+"/"+address)
}
