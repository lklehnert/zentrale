package datastore

/*
#include "../agent/libzentrale_engine.h"
#include <stdbool.h>
typedef struct NativeStore NativeStore;
typedef struct { void *data; size_t len; char *error; } NativeBytes;
char *zentrale_database_prepare(_GoString_,bool,NativeStore **);
void zentrale_database_close(NativeStore *);
void zentrale_release_bytes(NativeBytes);
NativeBytes zentrale_secret(NativeStore *,_GoString_);
NativeBytes zentrale_signing_key(NativeStore *);
NativeBytes zentrale_identity(NativeStore *,char **);
NativeBytes zentrale_agent_key(NativeStore *,_GoString_,bool,const void *,size_t);
char *zentrale_secret_change(NativeStore *,bool,_GoString_,const void *,size_t,_GoString_,_GoString_,_GoString_,_GoString_,_GoString_);
NativeBytes zentrale_enqueue(NativeStore *,_GoString_,_GoString_,_GoString_,bool,bool *);
NativeBytes zentrale_input_files(NativeStore *,_GoString_,_GoString_,_GoString_);
void zentrale_free(char *);
*/
import "C"

import (
	"database/sql"
	"encoding/json"
	"errors"
	"sync"
	"unsafe"

	"github.com/lklehnert/zentrale/domain"
)

// Only the native connection is serialized. The other runtime connections
// remain available to readers throughout credential and identity updates.
type nativeStore struct {
	mu     sync.Mutex
	handle *C.NativeStore
}

func (s *nativeStore) close() {
	s.mu.Lock()
	defer s.mu.Unlock()
	C.zentrale_database_close(s.handle)
	s.handle = nil
}

func initializeSchema(path string, temporary bool) (*nativeStore, error) {
	s := new(nativeStore)
	if err := nativeError(C.zentrale_database_prepare(path, C.bool(temporary), &s.handle)); err != nil {
		return nil, err
	}
	return s, nil
}

func nativeError(message *C.char) error {
	if message == nil {
		return nil
	}
	defer C.zentrale_free(message)
	return errors.New(C.GoString(message))
}

func (i *Instance) nativeBytes(query func(*C.NativeStore) C.NativeBytes) ([]byte, error) {
	if i == nil || i.native == nil {
		return nil, errClosed
	}
	native := i.native
	native.mu.Lock()
	defer native.mu.Unlock()
	if native.handle == nil || i.Closed() {
		return nil, errClosed
	}
	result := query(native.handle)
	defer C.zentrale_release_bytes(result)
	if result.error != nil {
		return nil, errors.New(C.GoString(result.error))
	}
	if result.data == nil {
		return nil, sql.ErrNoRows
	}
	return C.GoBytes(result.data, C.int(result.len)), nil
}

func (i *Instance) Credential(name string) ([]byte, error) {
	return i.nativeBytes(func(db *C.NativeStore) C.NativeBytes {
		i.readQueries.Add(1)
		return C.zentrale_secret(db, name)
	})
}

func (i *Instance) SessionSigningKey() ([]byte, error) {
	return i.nativeBytes(func(db *C.NativeStore) C.NativeBytes { return C.zentrale_signing_key(db) })
}

func (i *Instance) initializeInstallationIdentity() (string, string, error) {
	var id *C.char
	token, err := i.nativeBytes(func(db *C.NativeStore) C.NativeBytes { return C.zentrale_identity(db, &id) })
	if err != nil {
		return "", "", err
	}
	defer C.zentrale_free(id)
	defer clear(token)
	return C.GoString(id), string(token), nil
}

func (i *Instance) agentKey(agent string, compatible bool, candidate []byte) ([]byte, error) {
	return i.nativeBytes(func(db *C.NativeStore) C.NativeBytes {
		return C.zentrale_agent_key(db, agent, C.bool(compatible), unsafe.Pointer(unsafe.SliceData(candidate)), C.size_t(len(candidate)))
	})
}

func (i *Instance) changeCredential(remove bool, name string, value []byte, kind, id, parent, data string) error {
	if i == nil || i.native == nil {
		return errClosed
	}
	native := i.native
	native.mu.Lock()
	defer native.mu.Unlock()
	if native.handle == nil || i.Closed() {
		return errClosed
	}
	return nativeError(C.zentrale_secret_change(native.handle, C.bool(remove), name, unsafe.Pointer(unsafe.SliceData(value)), C.size_t(len(value)), kind, id, parent, data, resourceCreatedAt()))
}

func (i *Instance) SetCredential(name string, value []byte) error {
	return i.changeCredential(false, name, value, "", "", "", "")
}

func (i *Instance) SaveCredentialResource(name string, value []byte, kind, id, parent string, public any) error {
	if name == "" || kind == "" || id == "" {
		return errors.New("credential name, resource kind and id are required")
	}
	data, err := json.Marshal(public)
	if err != nil {
		return err
	}
	return i.changeCredential(false, name, value, kind, id, parent, string(data))
}

func (i *Instance) DeleteCredentialResource(name, kind, id string) error {
	return i.changeCredential(true, name, nil, kind, id, "", "")
}

func (i *Instance) DeleteCredential(name string) error {
	return i.DeleteCredentialResource(name, "", "")
}

func (i *Instance) Enqueue(actor string, input domain.AgentInput, available bool) (domain.AgentInput, bool, error) {
	var fresh C.bool
	var saved domain.AgentInput
	request, err := json.Marshal(input)
	if err != nil {
		return saved, false, err
	}
	data, err := i.nativeBytes(func(db *C.NativeStore) C.NativeBytes {
		return C.zentrale_enqueue(db, actor, string(request), resourceCreatedAt(), C.bool(available), &fresh)
	})
	if err == nil {
		err = json.Unmarshal(data, &saved)
	}
	return saved, bool(fresh), err
}

func (i *Instance) InputFiles(agent, project string, ids []string) ([]domain.Attachment, error) {
	if len(ids) == 0 {
		return []domain.Attachment{}, nil
	}
	raw, err := json.Marshal(ids)
	if err != nil {
		return nil, err
	}
	data, err := i.nativeBytes(func(db *C.NativeStore) C.NativeBytes {
		i.readQueries.Add(1)
		return C.zentrale_input_files(db, agent, project, string(raw))
	})
	var files []domain.Attachment
	if err == nil {
		err = json.Unmarshal(data, &files)
	}
	return files, err
}
