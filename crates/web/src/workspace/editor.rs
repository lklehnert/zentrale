use super::*;
use crate::browser::{post, window};
use forms::{load, text};
use wasm_bindgen_futures::spawn_local;

const SESSION: &str = "editorSession";
const START: &str = "startEditor";
const STOP: &str = "stopEditor";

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
        let Some(agent) = self.chat.agent.as_ref() else {
            return;
        };
        if !self.chat.can_write() || self.private.is_some() || !valid_id(&agent.id) {
            return;
        }
        let chat = agent.id.clone();
        load(SESSION, json!({"id":chat}), move |data| {
            let session = text(&data["editorSession"], "id").to_owned();
            let form = Form::new("VS Code", tr("Schließen"), "", json!({})).link(
                tr("VS Code in neuem Tab öffnen ↗"),
                &format!("/#/editor/{chat}"),
            );
            if valid_id(&session) {
                form.secondary(tr("Editor beenden"), move || {
                    Form::new(
                        tr("Editor beenden?"),
                        tr("Beenden"),
                        STOP,
                        json!({"id":chat,"session":session}),
                    )
                    .save();
                })
                .save();
            } else {
                form.save();
            }
        });
    }
}

pub(super) fn launch(target: Editor, _account: Value) {
    let path = location();
    let status = window()
        .document()
        .unwrap()
        .get_element_by_id("startup")
        .unwrap();
    status.set_text_content(None);
    forms::append(&status, "h1", tr("VS Code öffnen"));
    spawn_local(async move {
        let result = post(START, json!({"id":target.workspace})).await;
        if location() != path {
            return;
        }
        if let Ok(data) = &result {
            let session = &data["startEditor"]["session"];
            if let Some(url) = target.session_url(text(session, "id"), text(session, "url"))
                && let Ok(url) = web_sys::Url::new_with_base(
                    &url,
                    &window().location().origin().unwrap_or_default(),
                )
            {
                let appearance = crate::appearance::current();
                url.search_params().set("locale", appearance.locale());
                url.search_params()
                    .set("theme", if appearance.dark { "dark" } else { "light" });
                if window().location().replace(&url.href()).is_ok() {
                    return;
                }
            }
        }
        status.set_text_content(None);
        forms::append(
            &status,
            "p",
            &result
                .err()
                .unwrap_or_else(|| tr("Der Editor konnte nicht gestartet werden.").into()),
        );
        let link = forms::append(&status, "a", tr("Zur Unterhaltung"));
        let _ = link.set_attribute("href", &Route::Chat(target.workspace).path());
    });
}
