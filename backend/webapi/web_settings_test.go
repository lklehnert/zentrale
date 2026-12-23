package webapi

import (
	"net/http"
	"net/http/cookiejar"
	"testing"
)

func TestWebSettingsRequireAdminAndHideKeys(t *testing.T) {
	admin := newAPIFixture(t)
	requireData(t, admin.query(t, `mutation{setup(username:"owner",password:"correct test password",commitIdentity:{name:"Owner",email:"owner@example.org"})}`, nil))
	requireData(t, admin.query(t, `mutation{saveUser(input:{username:"member",role:"user"},password:"member test password"){id}}`, nil))
	jar, err := cookiejar.New(nil)
	if err != nil {
		t.Fatal(err)
	}
	member := *admin
	member.client = &http.Client{Jar: jar}
	requireData(t, member.query(t, `mutation{login(username:"member",password:"member test password")}`, nil))
	const read = `{webSettings{provider parallelKeySet tinfoilKeySet}}`
	const write = `mutation($key:String){saveWebSettings(provider:"parallel",parallelKey:$key){provider parallelKeySet tinfoilKeySet}}`
	vars := map[string]any{"key": "admin-private-key"}
	if member.query(t, read, nil)["errors"] == nil || member.query(t, write, vars)["errors"] == nil {
		t.Fatal("non-admin accessed web settings")
	}
	requireData(t, admin.query(t, write, vars))
	settings := requireData(t, admin.query(t, read, nil))["webSettings"].(map[string]any)
	if settings["provider"] != "parallel" || settings["parallelKeySet"] != true || settings["tinfoilKeySet"] != false || len(settings) != 3 {
		t.Fatal(settings)
	}
	if admin.query(t, `{webSettings{parallelKey tinfoilKey}}`, nil)["errors"] == nil {
		t.Fatal("schema exposed keys")
	}
}
