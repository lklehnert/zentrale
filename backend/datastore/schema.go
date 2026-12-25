package datastore

/*
#include "../agent/libzentrale_engine.h"
char *zentrale_storage(void);
char *zentrale_database_prepare(_GoString_ path);
char *zentrale_model_policy(_GoString_ rows, int revision, size_t count, char **error);
void zentrale_free(char *);
*/
import "C"

import (
	"encoding/json"
	"errors"

	"github.com/lklehnert/zentrale/domain"
)

type schemaPlan struct {
	Account struct {
		ByID, ByName, Password, OIDC, List, HasUsers, ChatOwner                string
		First, Insert, Register, Update, Expire, Issue, Session, Valid, Logout string
	}
	Conversation struct {
		Create, Access, Header, Environment, ExportThreads, Directory, Sidebar, ByUser, ByWorkspace                                                   string
		Workspace, HasRecipients, Recipients, Share, Owned, Activity, VmExpired, Retire, Hosts, Owners, Expired, HasModel, PendingCleanup, Workspaces string
	}
	ModelProviders, Releases                  string
	PublishModels, CatalogReady, Estimate     string
	KeyList, KeyUsage                         string
	Usage                                     struct{ Save, Report, Shared, Monthly, Detach, Summary string }
	Transcript, ToolCommand                   string
	Seed                                      string
	Tables                                    []string
	DescribeModels, SearchModels, CheckModels string
	Choice, MemoryReceipt                     string
	Routes                                    map[string]string
}

// The plan is constant across all connections. There is no native call or
// JSON parsing on the database read/write path.
var layout = func() schemaPlan {
	raw := C.zentrale_storage()
	defer C.zentrale_free(raw)
	var plan schemaPlan
	if err := json.Unmarshal([]byte(C.GoString(raw)), &plan); err != nil {
		panic(err)
	}
	return plan
}()

func tableFor(kind string) string {
	if name := layout.Routes[kind]; name != "" {
		return name
	}
	return "extensions"
}

func initializeSchema(path string) error {
	if failure := C.zentrale_database_prepare(path); failure != nil {
		defer C.zentrale_free(failure)
		return errors.New(C.GoString(failure))
	}
	return nil
}

// Read all choices once. Rust validates and prepares the complete replacement
// before the revision-checked trigger changes any stored grants.
func (i *Instance) PublishReleases(policy domain.ModelPresetPolicy) error {
	if len(policy.Presets) > 1000 {
		return errors.New("select at most 1000 model presets")
	}
	choices, err := json.Marshal(policy.Choices())
	if err != nil {
		return err
	}
	var rows string
	if err = i.readDB().QueryRow(layout.Releases, string(choices), false).Scan(&rows); err != nil {
		return err
	}
	var failure *C.char
	value := C.zentrale_model_policy(rows, C.int(policy.Revision), C.size_t(len(policy.Presets)), &failure)
	if failure != nil {
		defer C.zentrale_free(failure)
		return errors.New(C.GoString(failure))
	}
	defer C.zentrale_free(value)
	_, err = i.db.Exec(publishReleases, C.GoString(value))
	return err
}
