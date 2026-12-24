use super::*;
use crate::browser::request_json;
use forms::{append, rows, text};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, HtmlButtonElement, UrlSearchParams};

impl Workspace {
    pub(super) fn review(&mut self) {
        if let Some(agent) = &self.chat.agent {
            show(
                format!("/workspace-changes/{}", agent.id),
                !agent.project_id.is_empty() && self.can_write(),
                None,
            );
        }
    }
}

fn action(parent: &Element, title: &str, run: impl FnOnce(Element) + 'static) {
    let button: HtmlButtonElement = append(parent, "button", title).unchecked_into();
    button.set_type("button");
    let handle = Closure::once_into_js(move |event: web_sys::Event| {
        let button: Element = event.current_target().unwrap().unchecked_into();
        if let Some(group) = button.parent_element() {
            button.remove();
            run(group);
        }
    });
    button.set_onclick(Some(handle.unchecked_ref()));
}

fn show(url: String, write: bool, request: Option<Value>) {
    let parent = activity::panel("Git-Änderungen");
    let status = append(
        &parent,
        "p",
        match request.as_ref().map(|r| text(r, "action")) {
            Some("push") => "Push läuft …",
            Some("commit") => "Commit läuft …",
            _ => "Arbeitsordner wird gelesen …",
        },
    );
    let body = request
        .as_ref()
        .map_or(JsValue::UNDEFINED, |r| JsValue::from_str(&r.to_string()));
    spawn_local(async move {
        let result = request_json(&url, "application/json", &body).await;
        if !status.is_connected() {
            return;
        }
        let data = match result {
            Ok(data) => data,
            Err(error) => {
                status.set_text_content(Some(&error));
                return;
            }
        };
        status.remove();
        if let Some(r) = request {
            append(
                &parent,
                "p",
                if r["action"] == "push" {
                    "Push abgeschlossen."
                } else {
                    "Commit erstellt."
                },
            );
        }
        if data["truncated"] == true {
            append(
                &parent,
                "p",
                "Die Dateiliste ist unvollständig. Bitte prüfe die Änderungen im Arbeitsordner.",
            );
        }
        if rows(&data, "files").is_empty() {
            append(&parent, "p", "Keine lokalen Änderungen.");
        }
        for repo in rows(&data, "repositories") {
            let name = text(repo, "path");
            let branch = text(repo, "branch");
            let heading = if name == "." { "Arbeitsordner" } else { name };
            let title = format!("{heading} · {branch}");
            append(&parent, "h2", &title);
            let mut dirty = false;
            for file in rows(&data, "files")
                .iter()
                .filter(|f| f["repository"] == name)
            {
                dirty = true;
                let path = text(file, "path");
                if let Some(change) = rows(&data, "diffs").iter().find(|d| d["path"] == path) {
                    activity::diff(&parent, change);
                } else {
                    let group = append(&parent, "div", "");
                    let query = UrlSearchParams::new().unwrap();
                    query.set("path", path);
                    let endpoint = format!("{url}?{}", String::from(query.to_string()));
                    let stats = &file["stats"];
                    let title = if stats.is_null() {
                        path.to_owned()
                    } else {
                        format!("{}   +{}  −{}", path, stats["added"], stats["removed"])
                    };
                    action(&group, &title, move |group| load_file(group, endpoint));
                }
            }
            if !write || branch.is_empty() {
                continue;
            }
            for (key, label, available) in [
                (
                    "commit",
                    "Commit erstellen",
                    dirty && data["truncated"] != true,
                ),
                ("push", "Push", repo["canPush"] == true),
            ] {
                if !available {
                    continue;
                }
                let endpoint = url.clone();
                let info = title.clone();
                let target = text(repo, "pushTarget").to_string();
                let args = json!({"action":key,"repository":name,"revision":repo["revision"]});
                action(&parent, label, move |_| {
                    forms::close();
                    let form = Form::new(&info, label, "", args);
                    let form = if key == "commit" {
                        form.note("Alle Änderungen dieser Quelle in einem Commit speichern.")
                            .field("message", "Commit-Nachricht", "text", "")
                    } else {
                        form.note(&format!("Lokale Commits an {target} übertragen?"))
                    };
                    form.prepare(|r| {
                        zentrale_engine::access::review(r, true).map_err(String::from)
                    })
                    .show(move |r| show(endpoint.clone(), true, Some(r)));
                });
            }
        }
    });
}

fn load_file(group: Element, url: String) {
    let loading = append(&group, "p", "Änderungen werden geladen …");
    spawn_local(async move {
        let reply = request_json(&url, "application/json", &JsValue::UNDEFINED).await;
        if group.is_connected() {
            loading.remove();
            match reply {
                Ok(data) if data["diff"].is_object() => activity::diff(&group, &data["diff"]),
                Ok(_) => {
                    append(&group, "p", "Diese Änderung liegt nicht mehr vor.");
                }
                Err(error) => {
                    append(&group, "p", &error);
                }
            }
        }
    })
}
