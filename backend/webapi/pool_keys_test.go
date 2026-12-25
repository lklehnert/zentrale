package webapi

import (
	"reflect"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

func TestPoolKeyIsGeneratedAndExposedOnlyAsPublicSetupData(t *testing.T) {
	fixture := newAPIFixture(t)
	requireData(
		t,
		fixture.query(
			t,
			`mutation{setup(password:"correct test password",commitIdentity:{name:"Test",email:"test@example.org"})}`,
			nil,
		),
	)
	yaml := "id: pool\nname: Pool\nmax_machines: 1\nshared_home: true\nmachines:\n  - id: first\n    name: First\n    host: first.example.org\n    user: developer\n  - id: second\n    name: Second\n    host: second.example.org\n    user: developer\n"
	mutation := `mutation($yaml:String!){savePool(yaml:$yaml){id keyId machines{id keyId}}}`
	pool := requireData(t, fixture.query(t, mutation, map[string]any{
		"yaml": yaml,
	}))["savePool"].(map[string]any)

	keyID := pool["keyId"]

	for _, value := range pool["machines"].([]any) {
		if value.(map[string]any)["keyId"] != keyID {
			t.Fatal("pool members did not share the pool identity")
		}
	}

	keys := requireData(
		t,
		fixture.query(
			t,
			`query{sshKeys{id publicKey fingerprint purpose purposeId canDelete usages{kind id name}}}`,
			nil,
		),
	)["sshKeys"].([]any)
	if len(keys) != 1 {
		t.Fatal("pool creation did not generate exactly one key")
	}

	key := keys[0].(map[string]any)
	if key["id"] != keyID ||
		key["purpose"] != "pool" ||
		key["purposeId"] != "pool" ||
		key["canDelete"] != false ||
		!strings.HasPrefix(key["publicKey"].(string), "ssh-mldsa44-ed25519 ") {
		t.Fatal("public setup data or ownership was incorrect")
	}

	updated := requireData(
		t,
		fixture.query(
			t,
			mutation,
			map[string]any{
				"yaml": strings.Replace(yaml, "name: Pool", "name: Renamed pool", 1),
			},
		),
	)["savePool"].(map[string]any)
	if updated["keyId"] != keyID {
		t.Fatal("HTTP reimport changed pool identity")
	}

	knownHosts := "@cert-authority *.example.org " + key["publicKey"].(string) + "\n"
	configured := "# Shared pool for test runs\n" + yaml + "known_hosts: |\n  " + knownHosts
	requireData(t, fixture.query(t, mutation, map[string]any{
		"yaml": configured,
	}))
	listed := requireData(t, fixture.query(t, `query{pools{id knownHosts}}`, nil))["pools"].([]any)
	if len(listed) != 1 || listed[0].(map[string]any)["knownHosts"] != knownHosts {
		t.Fatal("pool CA was not persisted or exposed faithfully")
	}

	if fixture.query(t, mutation, map[string]any{"yaml": yaml + "known_hosts: invalid\n"})["errors"] == nil {
		t.Fatal("HTTP pool import accepted invalid host trust")
	}

	if fixture.query(t, mutation, map[string]any{"yaml": yaml + "key_id: 1\n"})["errors"] == nil {
		t.Fatal("HTTP pool import accepted a selected key")
	}

	if fixture.query(t, `query{sshKeys{x509Data}}`, nil)["errors"] == nil {
		t.Fatal("private key material entered the public schema")
	}

	readConfiguration := `query($id:String!){poolConfiguration(poolId:$id)}`
	variables := map[string]any{"id": "pool"}
	if got := requireData(t, fixture.query(t, readConfiguration, variables))["poolConfiguration"]; got != configured {
		t.Fatal("editor did not receive the original YAML")
	}
	edit := `mutation($id:String!,$yaml:String!){savePool(poolId:$id,yaml:$yaml){id name keyId}}`
	if response := fixture.query(t, edit, map[string]any{
		"id": "pool", "yaml": strings.Replace(configured, "id: pool", "id: another", 1),
	}); response["errors"] == nil {
		t.Fatal("edit accepted a different pool ID in the YAML")
	}
	if response := fixture.query(t, edit, map[string]any{
		"id": "missing", "yaml": strings.Replace(configured, "id: pool", "id: missing", 1),
	}); response["errors"] == nil {
		t.Fatal("edit recreated a missing pool")
	}
	editedYAML := strings.Replace(configured, "name: Pool", "name: Edited pool", 1)
	edited := requireData(t, fixture.query(t, edit, map[string]any{
		"id": "pool", "yaml": editedYAML,
	}))["savePool"].(map[string]any)
	if edited["id"] != "pool" || edited["name"] != "Edited pool" || edited["keyId"] != keyID {
		t.Fatalf("edit did not update the original pool in place: %v", edited)
	}
	if got := requireData(t, fixture.query(t, readConfiguration, variables))["poolConfiguration"]; got != editedYAML {
		t.Fatal("editor did not receive the last saved YAML")
	}

	// Pools saved before the editor, or rewritten after losing a member, have no YAML source.
	var stored domain.Pool
	if err := fixture.engine.Store.Load("pool", "pool", &stored); err != nil {
		t.Fatal(err)
	}
	if err := fixture.engine.Store.Save("pool", stored.ID, "", stored); err != nil {
		t.Fatal(err)
	}
	legacyYAML := requireData(t, fixture.query(t, readConfiguration, variables))["poolConfiguration"].(string)
	legacy, err := remote.ParsePool(legacyYAML)
	expected, expectedErr := remote.ParsePool(editedYAML)
	if err != nil || expectedErr != nil || !reflect.DeepEqual(legacy, expected) {
		t.Fatalf("reconstructed YAML changed the configuration: %v\n%s", err, legacyYAML)
	}
}

func TestPersonalPoolAccessAndSSHIdentityAreScopedToItsOwner(t *testing.T) {
	admin, bob, bobID := settingsAccounts(t)
	const save = `mutation($yaml:String!,$personal:Boolean!,$id:String){
		savePool(yaml:$yaml,personal:$personal,poolId:$id){id ownerId keyId}
	}`
	yaml := "id: private-pool\nname: My pool\nmax_machines: 1\nshared_home: true\nmachines:\n  - id: worker\n    name: Worker\n    host: 127.0.0.1\n    port: 1\n    user: bob\n"
	private := map[string]any{"yaml": yaml, "personal": true}
	global := map[string]any{"yaml": yaml, "personal": false}
	rejectSettings(t, bob, save, global)
	pool := requireData(t, bob.query(t, save, private))["savePool"].(map[string]any)
	if pool["ownerId"] != bobID {
		t.Fatal("personal pool has the wrong owner", pool)
	}
	rejectSettings(t, admin, save, global)
	rejectSettings(t, admin, save, private)

	keyID := int(pool["keyId"].(float64))
	if owner, err := admin.engine.Store.SSHKeyOwner(keyID); err != nil || owner != bobID {
		t.Fatal("pool SSH key has the wrong scope", owner, err)
	}
	member, err := admin.engine.Remote.Connector.Machine("private-pool/worker")
	if err != nil || member.OwnerID != bobID || member.KeyID != keyID {
		t.Fatal("pool member did not inherit the personal SSH identity", member, err)
	}
	const listed = `{pools(personal:true){id ownerId} sshKeys(personal:true){id purpose publicKey}}`
	own := requireData(t, bob.query(t, listed, nil))
	if len(own["pools"].([]any)) != 1 || len(own["sshKeys"].([]any)) != 1 {
		t.Fatal("private pool and its setup key were not listed", own)
	}
	other := requireData(t, admin.query(t, `{pools{id} private:pools(personal:true){id} sshKeys{id} executionTargets{id}}`, nil))
	for field, value := range other {
		if len(value.([]any)) != 0 {
			t.Fatal("personal resource leaked to the administrator", field, value)
		}
	}
	rejectSettings(t, bob, `{pools{id}}`, nil)
	const read = `{poolConfiguration(poolId:"private-pool")}`
	rejectSettings(t, admin, read, nil)
	if got := requireData(t, bob.query(t, read, nil))["poolConfiguration"]; got != yaml {
		t.Fatal("owner did not receive the original YAML")
	}

	const probe = `mutation{testPool(id:"private-pool"){totalMachines}}`
	rejectSettings(t, admin, probe, nil)
	rejectSettings(t, admin, `mutation{testMachine(id:"private-pool/worker"){connected}}`, nil)
	if got := requireData(t, bob.query(t, probe, nil))["testPool"].(map[string]any)["totalMachines"]; got != float64(1) {
		t.Fatal("owner could not check the pool", got)
	}
	const saveProject = `mutation{saveProject(input:{id:"pooled-work",name:"Pooled work",managedWorkspace:true,poolIds:["private-pool"]}){id poolIds}}`
	rejectSettings(t, admin, saveProject, nil)
	requireData(t, bob.query(t, `mutation{setCommitIdentity(input:{name:"Bob",email:"bob@example.org"})}`, nil))
	rejectSettings(t, bob, saveProject, nil)
	existingWorkspace(t, admin, "pooled-work", bobID)
	project := requireData(t, bob.query(t, saveProject, nil))["saveProject"].(map[string]any)
	if !reflect.DeepEqual(project["poolIds"], []any{"private-pool"}) {
		t.Fatal("project did not retain its personal pool", project)
	}

	updated := requireData(t, bob.query(t, save, map[string]any{
		"id": "private-pool", "personal": true, "yaml": strings.Replace(yaml, "name: My pool", "name: Renamed", 1),
	}))["savePool"].(map[string]any)
	if updated["keyId"] != pool["keyId"] {
		t.Fatal("editing the pool rotated its SSH key")
	}
	const remove = `mutation{deleteResource(kind:"pool",id:"private-pool")}`
	rejectSettings(t, admin, remove, nil)
	requireData(t, bob.query(t, remove, nil))
	rejectSettings(t, bob, read, nil)
}
