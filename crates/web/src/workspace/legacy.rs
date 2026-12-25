//! Maintenance of imported, shared working directories. No creation path.
//! A regular conversation has its own files and uses git::Target instead.
use super::*;
use crate::browser::{label as tr, post};
use forms::{Submitted, append, element, load, rows, text};
use std::cell::RefCell;
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlElement, HtmlInputElement, HtmlSelectElement};

const CONFIG: &str = "query($keys:Boolean!){executionTargets{id name kind} commitIdentity{name email} sshKeys @include(if:$keys){id name publicKey canDelete}}";
const SAVE: &str = "mutation($input:ProjectInput!){saveProject(input:$input){id}}";
const CONNECT: &str = "mutation($projectId:String!,$connectionId:String!,$repositoryId:String!){connectRepository(projectId:$projectId,connectionId:$connectionId,repositoryId:$repositoryId){id}}";
const MOVE: &str = "mutation($projectId:String!,$machineId:String,$poolId:String){moveProject(projectId:$projectId,machineId:$machineId,poolId:$poolId)}";

pub(super) fn open(mode: &str, v: Value) {
    match mode {
        "move" => load("{executionTargets{id name kind}}", json!({}), move |data| {
            relocate(v, &data)
        }),
        "workspace" => load(CONFIG, json!({"keys":v["keys"]}), move |data| {
            edit(v, &data)
        }),
        "source" => source(&v),
        "connect-source" => {
            let title = tr("Repository verbinden", "Connect repository");
            let form = Form::new(title, tr("Verbinden", "Connect"), CONNECT, v);
            repository(form, &Value::Null, None);
        }
        _ => unreachable!(),
    }
}

fn source(data: &Value) {
    let input = &data["input"];
    let mut form = Form::new(
        tr("Quelle konfigurieren", "Configure source"),
        tr("Speichern", "Save"),
        "mutation($input:SourceInput!){saveSource(input:$input){id}}",
        json!({"input":input}),
    )
    .field(
        "input.name",
        tr("Verzeichnisname", "Directory name"),
        "text",
        text(input, "name"),
    );
    if text(input, "bindingId").is_empty() && input["projectRoot"] != true {
        form = form.field("input.url", "SSH-URL", "text", text(input, "url"));
        form.control::<HtmlInputElement>("input.url")
            .set_placeholder("git@github.com:owner/repository.git");
        keys::selector(&mut form, data, input, "source", None);
    }
    form.check(
        "input.readOnly",
        tr("Nur lesend einbinden", "Mount read-only"),
        input["readOnly"] == true,
    )
    .save();
}

fn target(project: &Value) -> Option<Value> {
    match (rows(project, "machineIds"), rows(project, "poolIds")) {
        ([id], []) => Some(json!({"machineId":id,"poolId":""})),
        ([], [id]) => Some(json!({"machineId":"","poolId":id})),
        _ => None,
    }
}
fn destination(form: Form, data: &Value, exclude: Option<Value>) -> Form {
    let choices = rows(data, "executionTargets").iter().filter_map(|row| {
        let (prefix, ids) = match text(row, "kind") {
            "machine" => (
                tr("Fernmaschine", "Remote machine"),
                json!({"machineId":row["id"],"poolId":""}),
            ),
            "pool" => ("Pool", json!({"machineId":"","poolId":row["id"]})),
            _ => return None,
        };
        (Some(&ids) != exclude.as_ref()).then(|| (format!("{prefix}: {}", text(row, "name")), ids))
    });
    let form = form.select(
        "destination",
        tr("Fernmaschine oder Pool", "Remote machine or pool"),
        choices,
        &Value::Null,
    );
    form.control::<HtmlSelectElement>("destination")
        .set_selected_index(-1);
    form
}

fn relocate(v: Value, data: &Value) {
    let form = Form::new(
        tr("Projekt umziehen", "Move project"),
        tr("Umzug starten", "Start move"),
        MOVE,
        json!({"projectId":v["id"]}),
    );
    destination(form,data,target(&v))
        .note(tr("Der Umzug stoppt laufende Unterhaltungen und Jobs. Schließe vorher Editoren und Terminals. Zentrale überträgt den Arbeitsbereich mit Git-Daten und verwaltetem Speicher. Nach der Prüfung räumt Zentrale das alte Setup auf. Am Ziel startet bei Bedarf eine frische VM.",
        "Moving stops running conversations and jobs. Close editors and terminals first. Zentrale transfers the workspace with its Git data and managed storage. After verification it cleans up the old setup. A fresh VM starts on demand at the destination."))
        .prepare(|v|{
            let dest=v.as_object_mut().unwrap().remove("destination").unwrap();
            v["machineId"]=dest["machineId"].clone();
            v["poolId"]=dest["poolId"].clone();
            Ok(())
        })
        .show(move |_| {
            let path=format!("#/projects/{}",web_sys::js_sys::encode_uri_component(text(&v,"id")).as_string().unwrap());
            if location().split('?').next()!=Some(&path) {navigate(&path)}
        });
}

fn edit(v: Value, data: &Value) {
    let p = &v["project"];
    let mut input = json!({"id":p["id"],"machineIds":p["machineIds"],"poolIds":p["poolIds"]});
    for field in ["directory", "managedWorkspace"] {
        if let Some(value) = p.get(field) {
            input[field] = value.clone()
        }
    }
    let mut form = Form::new(
        text(&v, "title"),
        tr("Speichern", "Save"),
        SAVE,
        json!({"input":input}),
    )
    .field("input.name", "Name", "text", text(p, "name"))
    .field(
        "input.emoji",
        tr("Projekt-Emoji (optional)", "Project emoji (optional)"),
        "blank",
        text(p, "emoji"),
    );
    if target(p).is_none() {
        form = destination(form, data, None);
    }
    form = form
        .field(
            "input.commitName",
            tr("Commit-Name (optional)", "Commit name (optional)"),
            "blank",
            text(p, "commitName"),
        )
        .field(
            "input.commitEmail",
            tr("Commit-E-Mail (optional)", "Commit email (optional)"),
            "email?",
            text(p, "commitEmail"),
        )
        .note(tr(
            "Lass beide Felder leer, um die Commit-Identität des Besitzers zu verwenden.",
            "Leave both fields empty to use the owner's commit identity.",
        ));
    for (field, key) in [("input.commitName", "name"), ("input.commitEmail", "email")] {
        form.control::<HtmlInputElement>(field)
            .set_placeholder(text(&data["commitIdentity"], key))
    }
    repository(form, p, (v["keys"] == true).then_some(data));
}

type Choice = Rc<RefCell<Value>>;

fn repository(mut form: Form, p: &Value, keys: Option<&Value>) {
    let standalone = p.is_null();
    let chosen = Choice::new(RefCell::new(
        json!({"gitConnectionId":text(p,"gitConnectionId"),"repositoryId":text(p,"repositoryId"),"repositoryName":text(p,"repositoryName")}),
    ));
    let accounts = append(&form.controls, "div", "");
    accounts.set_id("git-accounts");
    let status = append(&form.controls, "p", text(p, "repositoryName"));
    status.set_id("git-selection");
    status.set_attribute("aria-live", "polite").unwrap();
    if let Some(keys) = keys {
        let group = append(&form.controls, "fieldset", "");
        group.set_id("direct");
        form.controls = group;
        form = form.field(
            "input.repositorySshUrl",
            tr("Repository-SSH-URL", "Repository SSH URL"),
            "text",
            text(p, "repositorySshUrl"),
        );
        form.control::<HtmlInputElement>("input.repositorySshUrl")
            .set_placeholder("git@example.org:team/repository.git");
        keys::selector(&mut form, keys, p, "repository", Some(false));
        form.controls = element("controls");
        Form::button(&form.controls, "", || direct(!is_direct())).set_id("git-mode");
        direct(
            !text(p, "repositorySshUrl").is_empty()
                || p["repositorySshKeyId"].as_u64().unwrap_or_default() > 0,
        );
    }
    if !standalone {
        let selection = chosen.clone();
        Form::button(
            &form.controls,
            tr("Auswahl entfernen", "Clear selection"),
            move || {
                *selection.borrow_mut() = Value::Null;
                element("git-selection").set_text_content(None);
                if let Some(input) = element("controls")
                    .query_selector("[name='input.repositorySshUrl']")
                    .unwrap()
                {
                    input.unchecked_into::<HtmlInputElement>().set_value("");
                    element("auth-key")
                        .unchecked_into::<HtmlSelectElement>()
                        .set_value("");
                    element("key-copy").set_text_content(None);
                    direct(false);
                }
            },
        );
        let paths = rows(p, "repositoryCheckoutPaths")
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        form=form.multiline("paths",tr("Checkout-Verzeichnisse (optional)","Checkout directories (optional)"),&paths)
            .note(tr("Ein Verzeichnis pro Zeile. Leer lassen für einen vollständigen Checkout. Dateien auf oberster Ebene werden immer ausgecheckt.","One directory per line. Leave empty for a full checkout. Top-level files are always checked out."));
        form.control::<web_sys::HtmlTextAreaElement>("paths")
            .set_rows(3);
    }
    accounts_load(chosen.clone(), text(p, "gitConnectionId").into());
    form.execute(
        move |mut args, _| {
            let selected = chosen.borrow().clone();
            let direct = is_direct();
            async move {
                if standalone {
                    if text(&selected, "repositoryId").is_empty() {
                        return Err(tr("Wähle ein Repository.", "Select a repository.").into());
                    }
                    args["connectionId"] = selected["gitConnectionId"].clone();
                    args["repositoryId"] = selected["repositoryId"].clone();
                    return post(CONNECT, args).await.map(Submitted::Finish);
                }
                let mut input = args["input"].take();
                if let Some(dest) = args.get("destination") {
                    for (key, out) in [("machineId", "machineIds"), ("poolId", "poolIds")] {
                        input[out] = if text(dest, key).is_empty() {
                            json!([])
                        } else {
                            json!([dest[key]])
                        };
                    }
                }
                if !direct {
                    input["repositorySshUrl"] = json!("");
                    input["repositorySshKeyId"] = json!(0);
                }
                for field in ["gitConnectionId", "repositoryId", "repositoryName"] {
                    input[field] = json!(if direct { "" } else { text(&selected, field) });
                }
                let paths = text(&args, "paths")
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                input["repositoryCheckoutPaths"] =
                    if direct || !text(&input, "repositoryId").is_empty() {
                        json!(paths.collect::<Vec<_>>())
                    } else {
                        json!([])
                    };
                post(SAVE, json!({"input":input}))
                    .await
                    .map(Submitted::Finish)
            }
        },
        |_| {},
    );
}

fn is_direct() -> bool {
    element("controls")
        .query_selector("#direct:not([disabled])")
        .unwrap()
        .is_some()
}
fn direct(enabled: bool) {
    let direct = element("direct").unchecked_into::<HtmlElement>();
    direct.set_hidden(!enabled);
    if enabled {
        direct.remove_attribute("disabled").unwrap()
    } else {
        direct.set_attribute("disabled", "").unwrap()
    }
    for id in ["git-accounts", "git-selection"] {
        element(id)
            .unchecked_into::<HtmlElement>()
            .set_hidden(enabled)
    }
    element("git-mode").set_text_content(Some(if enabled {
        tr("Über Git-Dienst auswählen", "Select via Git service")
    } else {
        tr("SSH-URL eingeben", "Enter SSH URL")
    }));
}

fn accounts_load(chosen: Choice, current: String) {
    let container = element("git-accounts");
    spawn_local(async move {
        let result = post(git::CONNECTIONS, json!({})).await;
        if !container.is_connected() {
            return;
        }
        container.set_text_content(None);
        let data = match result {
            Ok(data) => data,
            Err(error) => {
                append(&container, "p", &error);
                Form::button(&container, tr("Erneut versuchen", "Retry"), move || {
                    accounts_load(chosen.clone(), current.clone())
                });
                return;
            }
        };
        let accounts = rows(&data, "gitConnections");
        if accounts.is_empty() {
            return;
        }
        let select = append(
            &append(&container, "label", tr("Git-Dienst", "Git service")),
            "select",
            "",
        )
        .unchecked_into::<HtmlSelectElement>();
        let preferred = accounts
            .iter()
            .find(|c| c["id"] == current)
            .or_else(|| accounts.iter().find(|c| c["connected"] == true));
        for account in accounts {
            append(&select, "option", &git::label(account))
                .set_attribute("value", text(account, "id"))
                .unwrap();
        }
        if let Some(account) = preferred {
            select.set_value(text(account, "id"))
        }
        select.set_id("forge");
        let actions = append(&container, "div", "");
        actions.set_id("git-actions");
        let render = move || {
            let id = element("forge")
                .unchecked_into::<HtmlSelectElement>()
                .value();
            let Some(account) = rows(&data, "gitConnections")
                .iter()
                .find(|c| c["id"] == id)
                .cloned()
            else {
                return;
            };
            let actions = element("git-actions");
            actions.set_text_content(None);
            let chosen = chosen.clone();
            if account["connected"] == true && account["reauthorizationRequired"] != true {
                Form::button(
                    &actions,
                    tr("Repository auswählen", "Select repository"),
                    move || {
                        let current = chosen.borrow();
                        let value = json!({"id":id,"repositoryId":if current["gitConnectionId"]==id{ text(&current,"repositoryId") }else{""}});
                        let chosen = chosen.clone();
                        forms::child(
                            move || git::choose(value),
                            move |reply| {
                                if let Ok(value) = serde_json::from_str::<Value>(&reply) {
                                    element("git-selection")
                                        .set_text_content(Some(text(&value, "repositoryName")));
                                    *chosen.borrow_mut() = value;
                                }
                            },
                        )
                    },
                );
            } else {
                let name = match text(&account, "kind") {
                    "github" => "GitHub".to_owned(),
                    "gitlab" => "GitLab".to_owned(),
                    _ => git::label(&account),
                };
                let caption = if tr("de", "en") == "de" {
                    format!("{name} verbinden")
                } else {
                    format!("Connect {name}")
                };
                Form::button(&actions, &caption, move || {
                    let (id, chosen) = (id.clone(), chosen.clone());
                    let account = account.clone();
                    forms::child(
                        move || git::connect(account, false),
                        move |_| accounts_load(chosen.clone(), id.clone()),
                    )
                });
            }
        };
        render();
        select.set_onchange(Some(
            Closure::<dyn Fn()>::new(render)
                .into_js_value()
                .unchecked_ref(),
        ));
        append(
            &container,
            "p",
            tr(
                "Ein eigener Deploy-Key erlaubt Lesen und Schreiben. Vorhandene Repo-Schlüssel werden wiederverwendet.",
                "A deploy key permits reading and writing. Existing repository keys are reused.",
            ),
        );
    });
}
