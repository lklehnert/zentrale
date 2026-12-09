package webapi

import (
	"encoding/json"
	"net/http"
	"net/http/cookiejar"
	"strings"
	"testing"
)

func TestShortChatEmailSettingsRequireAdminAndHidePasswords(t *testing.T) {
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
	const read = `{shortChatEmailSettings{enabled protocol endpoint passwordSet smtpPasswordSet allowedDomains aliases{address username}}}`
	const write = `mutation($input:ShortChatEmailSettingsInput!,$password:String,$smtpPassword:String){
		saveShortChatEmailSettings(input:$input,password:$password,smtpPassword:$smtpPassword){enabled passwordSet smtpPasswordSet}}`
	vars := map[string]any{
		"input":    map[string]any{"protocol": "jmap", "endpoint": "https://mail.example.org/jmap", "allowedDomains": []string{"Example.org"}},
		"password": "private-jmap-token", "smtpPassword": "private-smtp-password",
	}
	if member.query(t, read, nil)["errors"] == nil || member.query(t, write, vars)["errors"] == nil {
		t.Fatal("regular user could read or change settings")
	}
	requireData(t, admin.query(t, write, vars))
	lookup := requireData(t, admin.query(t, read, nil))
	settings := lookup["shortChatEmailSettings"].(map[string]any)
	if settings["enabled"] != false || settings["passwordSet"] != true || settings["smtpPasswordSet"] != true ||
		settings["allowedDomains"].([]any)[0] != "example.org" {
		t.Fatalf("unexpected settings: %v", settings)
	}
	encoded, _ := json.Marshal(lookup)
	if strings.Contains(string(encoded), "private-") {
		t.Fatal("credentials were included in settings output")
	}
	if admin.query(t, `{shortChatEmailSettings{password smtpPassword}}`, nil)["errors"] == nil {
		t.Fatal("credential fields exist on the response schema")
	}
}
