use super::*;
use crate::browser::{label, post, preference, window};
use forms::{load, text};
use wasm_bindgen_futures::spawn_local;

const SESSION: &str = "query($id:String!,$agent:String!){
    editorSession(projectId:$id,agentId:$agent){id machineName sandbox}}";
const START: &str = "mutation($id:String!,$agent:String!){
    startEditor(projectId:$id,agentId:$agent){session{id url} error
    hostKey{host fingerprint publicKey ownerId repositorySourceId previousFingerprint}}}";
const STOP: &str =
    "mutation($id:String!,$session:String!){stopEditor(projectId:$id,sessionId:$session)}";

#[wasm_bindgen(inline_js = "
export async function connectTerminal(dialog, group, id) {
    const {openTerminal} = await import('/terminal.js');
    if(dialog.open) openTerminal(dialog, group, id);
}
")]
extern "C" {
    #[wasm_bindgen(catch,js_name=connectTerminal)]
    async fn connect_terminal(
        dialog: &web_sys::HtmlDialogElement,
        group: &str,
        id: &str,
    ) -> Result<JsValue, JsValue>;
}

impl Workspace {
    pub(super) fn terminal(&mut self) {
        let Some(a) = self.chat.agent.as_ref() else {
            return;
        };
        if !self.can_write()
            || self.private.is_some()
            || !valid_id(&a.id)
            || (!a.project_id.is_empty() && !valid_id(&a.project_id))
        {
            return;
        }
        let (group, id) = (a.project_id.clone(), a.id.clone());
        let doc = window().document().unwrap();
        let dialog = doc
            .get_element_by_id("terminal")
            .unwrap()
            .unchecked_into::<web_sys::HtmlDialogElement>();
        if dialog.show_modal().is_err() {
            return;
        }
        spawn_local(async move {
            if connect_terminal(&dialog, &group, &id).await.is_err() {
                dialog.close();
                Form::new("VM-Terminal", "Schließen", "", json!({}))
                    .error("Das Terminal konnte nicht geladen werden.")
                    .save();
            }
        });
    }
    pub(super) fn editor(&mut self) {
        let Some(a) = self.chat.agent.as_ref() else {
            return;
        };
        if !self.can_write()
            || self.private.is_some()
            || !valid_id(&a.id)
            || !valid_id(&a.project_id)
        {
            return;
        }
        let (id, agent) = (a.project_id.clone(), a.id.clone());
        load(SESSION, json!({"id":id,"agent":agent}), move |data| {
            let s = &data["editorSession"];
            let session = text(s, "id").to_owned();
            let running = valid_id(&session);
            let form = Form::new(
                "VS Code",
                if running { "Weiter" } else { "Schließen" },
                "",
                json!({}),
            )
            .link(
                "VS Code in neuem Tab öffnen ↗",
                &format!("/#/editor/{id}?agent={agent}"),
            );
            if !running {
                return form.save();
            }
            form.note(text(s, "machineName"))
                .note(text(s, "sandbox"))
                .choose(
                    "Laufende Sitzung",
                    settings::pick(&[("Webapp-Vorschau", "preview"), ("Editor beenden", "stop")]),
                    move |action| {
                        if action == "stop" {
                            Form::new(
                                "Editor beenden?",
                                "Beenden",
                                STOP,
                                json!({"id":id,"session":session}),
                            )
                            .note("Nicht gespeicherte Änderungen können verloren gehen.")
                            .save();
                        } else if action == "preview" {
                            let base = format!("/preview/{id}/{session}");
                            Form::new("Webapp-Vorschau", "Weiter", "", json!({}))
                                .field("port", "Port des Dev-Servers", "number", "1234")
                                .prepare(|data| match data["port"].as_u64() {
                                    Some(1..=9841 | 9843..=65535) => Ok(()),
                                    _ => Err("Wähle einen Port von 1 bis 65535 außer 9842.".into()),
                                })
                                .show(move |data| {
                                    Form::new("Webapp-Vorschau", "Schließen", "", json!({}))
                                        .link(
                                            "Vorschau öffnen ↗",
                                            &format!("{base}/{}/", data["port"]),
                                        )
                                        .save()
                                });
                        }
                    },
                );
        })
    }
}

// This runs in the new tab before initializing the GPUI renderer. A prompt
// for an unknown host must stay interactive until the user accepts it.
pub(super) fn launch(target: Editor, account: Value) {
    let route = location();
    let status = window()
        .document()
        .unwrap()
        .get_element_by_id("startup")
        .unwrap();
    let dark = preference("zentrale-theme", "dark");
    let document = status.owner_document().unwrap();
    let _ = document
        .document_element()
        .unwrap()
        .set_attribute("lang", label("de", "en"));
    if dark {
        document.body().unwrap().set_class_name("dark");
    }
    if let Some(cancel) = document.get_element_by_id("dismiss") {
        cancel.set_text_content(Some(label("Abbrechen", "Cancel")));
    }
    status.set_text_content(None);
    forms::append(&status, "h1", label("VS Code öffnen", "Open VS Code"));
    forms::append(
        &status,
        "p",
        label(
            "Der erste Start kann einige Minuten dauern.",
            "The first start may take a few minutes.",
        ),
    );
    spawn_local(async move {
        let result = post(START, json!({"id":target.workspace,"agent":target.agent})).await;
        if location() != route {
            return;
        }
        status.set_text_content(None);
        let back = forms::append(
            &status,
            "a",
            label("Zur Unterhaltung", "Back to conversation"),
        );
        let _ = back.set_attribute(
            "href",
            &format!(
                "/app/{}",
                Route::Legacy(target.workspace.clone(), target.agent.clone()).path()
            ),
        );
        let retry = forms::reload;
        let problem = match result {
            Err(error) => error,
            Ok(data) => {
                let start = &data["startEditor"];
                let key = &start["hostKey"];
                let session = &start["session"];
                let owner = text(key, "ownerId");
                if !text(key, "publicKey").is_empty() {
                    if owner.is_empty() || account["id"] == owner {
                        return machines::confirm_host(key, retry);
                    }
                    label(
                        "Nur der Inhaber dieses Kontos kann den Hostschlüssel bestätigen.",
                        "Only the account owner can confirm this host key.",
                    )
                    .into()
                } else if !text(start, "error").is_empty() {
                    text(start, "error").to_owned()
                } else if let Some(url) =
                    target.session_url(text(session, "id"), text(session, "url"))
                {
                    let Ok(url) =
                        web_sys::Url::new_with_base(&url, &window().location().origin().unwrap())
                    else {
                        return;
                    };
                    url.search_params().set("locale", label("de", "en"));
                    url.search_params()
                        .set("theme", if dark { "dark" } else { "light" });
                    let _ = window().location().replace(&url.href());
                    return;
                } else {
                    label(
                        "Die Editor-Adresse passt nicht zur Sitzung.",
                        "The editor address does not match the session.",
                    )
                    .into()
                }
            }
        };
        Form::new("VS Code", label("Erneut versuchen", "Retry"), "", json!({}))
            .error(&problem)
            .on_dismiss(move || {
                let _ = window().location().replace(&format!(
                    "/{}",
                    Route::Legacy(target.workspace.clone(), target.agent.clone()).path()
                ));
                let _ = window().location().reload();
            })
            .show(retry);
    });
}
