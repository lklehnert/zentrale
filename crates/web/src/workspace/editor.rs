use super::*;
use crate::browser::{post, window};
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
        if !self.chat.can_write()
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
                Form::new(tr("VM-Terminal"), tr("Schließen"), "", json!({}))
                    .error(tr("Das Terminal konnte nicht geladen werden."))
                    .save();
            }
        });
    }
    pub(super) fn editor(&mut self) {
        let Some(a) = self.chat.agent.as_ref() else {
            return;
        };
        if !self.chat.can_write()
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
                if running {
                    tr("Weiter")
                } else {
                    tr("Schließen")
                },
                "",
                json!({}),
            )
            .link(
                tr("VS Code in neuem Tab öffnen ↗"),
                &format!("/#/editor/{id}?agent={agent}"),
            );
            if !running {
                return form.save();
            }
            form.note(text(s, "machineName"))
                .note(text(s, "sandbox"))
                .choose(
                    tr("Laufende Sitzung"),
                    settings::pick(&[
                        (tr("Webapp-Vorschau"), "preview"),
                        (tr("Editor beenden"), "stop"),
                    ]),
                    move |action| {
                        if action == "stop" {
                            Form::new(
                                tr("Editor beenden?"),
                                tr("Beenden"),
                                STOP,
                                json!({"id":id,"session":session}),
                            )
                            .note(tr("Nicht gespeicherte Änderungen können verloren gehen."))
                            .save();
                        } else if action == "preview" {
                            let base = format!("/preview/{id}/{session}");
                            Form::new(tr("Webapp-Vorschau"), tr("Weiter"), "", json!({}))
                                .field("port", tr("Port des Dev-Servers"), "number", "1234")
                                .prepare(|data| match data["port"].as_u64() {
                                    Some(1..=9841 | 9843..=65535) => Ok(()),
                                    _ => {
                                        Err(tr("Wähle einen Port von 1 bis 65535 außer 9842.")
                                            .into())
                                    }
                                })
                                .show(move |data| {
                                    Form::new(tr("Webapp-Vorschau"), tr("Schließen"), "", json!({}))
                                        .link(
                                            tr("Vorschau öffnen ↗"),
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
    let dark = crate::appearance::current().dark;
    let document = status.owner_document().unwrap();
    if let Some(cancel) = document.get_element_by_id("dismiss") {
        cancel.set_text_content(Some(tr("Abbrechen")));
    }
    status.set_text_content(None);
    forms::append(&status, "h1", tr("VS Code öffnen"));
    forms::append(
        &status,
        "p",
        tr("Der erste Start kann einige Minuten dauern."),
    );
    spawn_local(async move {
        let result = post(START, json!({"id":target.workspace,"agent":target.agent})).await;
        if location() != route {
            return;
        }
        status.set_text_content(None);
        let back = forms::append(&status, "a", tr("Zur Unterhaltung"));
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
                    tr("Nur der Inhaber dieses Kontos kann den Hostschlüssel bestätigen.").into()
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
                    url.search_params()
                        .set("locale", crate::appearance::current().locale());
                    url.search_params()
                        .set("theme", if dark { "dark" } else { "light" });
                    let _ = window().location().replace(&url.href());
                    return;
                } else {
                    tr("Die Editor-Adresse passt nicht zur Sitzung.").into()
                }
            }
        };
        Form::new(
            "VS Code",
            crate::appearance::variant("Erneut versuchen", "Retry"),
            "",
            json!({}),
        )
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
