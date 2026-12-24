package datastore

import (
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"encoding/pem"
	"fmt"

	"golang.org/x/crypto/ssh"
)

// SSHPrivKey holds OpenSSH PEM or legacy SEC1 DER.
// The column name is retained for compatibility with existing databases.
type SSHPrivKey struct {
	ID        int
	X509Data  []byte
	Purpose   string
	PurposeID string
}

func (i *Instance) GenerateSSHKey() (*SSHPrivKey, error) {
	return i.GenerateSSHKeyFor("")
}

func (i *Instance) GenerateSSHKeyFor(ownerID string) (*SSHPrivKey, error) {
	data, err := generateSSHKeyData()
	if err != nil {
		return nil, err
	}
	return i.saveSSHKey(ownerID, data)
}

// GenerateCompatibleSSHKeyFor serves SSH implementations that do not accept
// hybrid authentication keys, including hosted forge deploy-key APIs.
func (i *Instance) GenerateCompatibleSSHKeyFor(ownerID string) (*SSHPrivKey, error) {
	data, err := generateCompatibleSSHKeyData()
	if err != nil {
		return nil, err
	}
	return i.saveSSHKey(ownerID, data)
}

func generateCompatibleSSHKeyData() ([]byte, error) {
	key, err := ecdsa.GenerateKey(elliptic.P521(), rand.Reader)
	if err != nil {
		return nil, fmt.Errorf("generate compatible SSH key: %w", err)
	}
	block, err := ssh.MarshalPrivateKey(key, "")
	if err != nil {
		return nil, fmt.Errorf("encode compatible SSH key: %w", err)
	}
	return pem.EncodeToMemory(block), nil
}

func (i *Instance) saveSSHKey(ownerID string, data []byte) (*SSHPrivKey, error) {
	if i.Closed() {
		return nil, errClosed
	}
	tx, err := i.db.Begin()
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	key := &SSHPrivKey{X509Data: data}
	if err := tx.QueryRow(`INSERT INTO private_ssh_keys(x509_data) VALUES (?) RETURNING id`, data).Scan(&key.ID); err != nil {
		return nil, err
	}
	if ownerID != "" {
		if _, err := tx.Exec(`INSERT INTO personal_ssh_keys(key_id,owner_id) VALUES (?,?)`, key.ID, ownerID); err != nil {
			return nil, err
		}
	}
	if err := tx.Commit(); err != nil {
		return nil, err
	}
	return key, nil
}

func (i *Instance) SSHKeyOwner(id int) (string, error) {
	var owner string
	err := i.readDB().QueryRow(`SELECT coalesce(p.owner_id,'') FROM private_ssh_keys AS k
		LEFT JOIN personal_ssh_keys AS p ON p.key_id=k.id WHERE k.id=?`, id).Scan(&owner)
	return owner, err
}

func (i *Instance) ListSSHKeysFor(ownerID string) ([]SSHPrivKey, error) {
	return i.listSSHKeys(&ownerID)
}

func (i *Instance) listSSHKeys(ownerID *string) ([]SSHPrivKey, error) {
	if i.Closed() {
		return nil, errClosed
	}
	rows, err := i.readDB().Query(`SELECT k.id,k.x509_data,k.purpose,k.purpose_id FROM private_ssh_keys AS k
 LEFT JOIN personal_ssh_keys AS p ON p.key_id=k.id WHERE ? IS NULL OR coalesce(p.owner_id,'')=? ORDER BY k.id`, ownerID, ownerID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	keys := make([]SSHPrivKey, 0)
	for rows.Next() {
		var k SSHPrivKey
		if err := rows.Scan(&k.ID, &k.X509Data, &k.Purpose, &k.PurposeID); err != nil {
			return nil, err
		}
		keys = append(keys, k)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	return keys, nil
}

func (i *Instance) IsTrustedSSHKeyFor(ownerID string, data []byte) (bool, error) {
	if ownerID == "" {
		return i.IsTrustedSSHKey(data)
	}
	var trusted bool
	err := i.readDB().QueryRow(`SELECT EXISTS (SELECT 1 FROM personal_known_ssh_keys WHERE owner_id=? AND x509_data=?)`, ownerID, data).Scan(&trusted)
	return trusted, err
}

func (i *Instance) SetSSHKeyTrustFor(ownerID string, data []byte, trust bool) error {
	if ownerID == "" {
		if trust {
			return i.TrustSSHKey(data)
		}
		return i.DistrustSSHKey(data)
	}
	if trust {
		_, err := i.db.Exec(`INSERT INTO personal_known_ssh_keys(owner_id,x509_data) VALUES (?,?) ON CONFLICT DO NOTHING`, ownerID, data)
		return err
	}
	_, err := i.db.Exec(`DELETE FROM personal_known_ssh_keys WHERE owner_id=? AND x509_data=?`, ownerID, data)
	return err
}

func generateSSHKeyData() ([]byte, error) {
	key, err := ssh.GenerateCompositeKey(ssh.KeyAlgoMLDSA44Ed25519)
	if err != nil {
		return nil, fmt.Errorf("generate hybrid SSH key: %w", err)
	}
	block, err := ssh.MarshalPrivateKey(key, "")
	if err != nil {
		return nil, fmt.Errorf("encode hybrid SSH key: %w", err)
	}
	return pem.EncodeToMemory(block), nil
}

// ListPrivSSHKeys retrieves the stored private keys. An empty table returns a
// non-nil empty slice; query or decoding failures return nil and a wrapped error.
func (i *Instance) ListPrivSSHKeys() ([]SSHPrivKey, error) {
	keys, err := i.listSSHKeys(nil)
	if err != nil {
		return nil, fmt.Errorf("ListPrivSSHKeys(): db retrieval failed: %w", err)
	}

	return keys, nil
}

// DropPrivSSHKey deletes the private key with the given database identifier.
// An identifier that is already absent succeeds; database failures return a
// wrapped error, including errClosed for a nil, uninitialized, or closed instance.
func (i *Instance) DropPrivSSHKey(keyId int) error {
	if err := i.dropUnusedSSHKey(keyId); err != nil {
		return fmt.Errorf("DropPrivSSHKey(): db deletion failed: %w", err)
	}

	return nil
}

// IsTrustedSSHKey reports whether these exact encoded key bytes are trusted.
// An unknown key returns false and nil. A database failure returns false and a
// wrapped error, keeping an untrusted key distinct from a failed lookup.
func (i *Instance) IsTrustedSSHKey(data []byte) (bool, error) {
	if i.Closed() {
		return false, fmt.Errorf("IsTrustedSSHKey(): %w", errClosed)
	}
	var trusted bool
	err := i.readDB().QueryRow("SELECT EXISTS (SELECT 1 FROM known_ssh_keys WHERE x509_data = ?)", data).Scan(&trusted)

	if err != nil {
		return false, fmt.Errorf("IsTrustedSSHKey(): db retrieval failed: %w", err)
	}

	return trusted, nil
}

// TrustSSHKey stores these encoded key bytes as trusted. Repeated calls for the
// same key succeed without creating duplicates. Comparison and storage use the
// complete byte sequence; database failures return a wrapped error.
func (i *Instance) TrustSSHKey(data []byte) error {
	if i.Closed() {
		return errClosed
	}
	_, err := i.db.Exec("INSERT INTO known_ssh_keys(x509_data) VALUES (?) ON CONFLICT DO NOTHING", data)
	if err != nil {
		return fmt.Errorf("TrustSSHKey(): db insertion failed: %w", err)
	}

	return nil
}

// DistrustSSHKey removes trust for these exact encoded key bytes. A key that is
// already absent succeeds; database failures return a wrapped error.
func (i *Instance) DistrustSSHKey(data []byte) error {
	if i.Closed() {
		return errClosed
	}
	if _, err := i.db.Exec("DELETE FROM known_ssh_keys WHERE x509_data=?", data); err != nil {
		return fmt.Errorf("DistrustSSHKey(): db deletion failed: %w", err)
	}

	return nil
}
