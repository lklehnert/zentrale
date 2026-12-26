//! Git login status arrives on the current session’s read-only subscription.
use super::{Form, forms};
use crate::{
    browser::{label, post, window},
    watch,
};
use forms::{append, element, text};
use serde_json::{Value, json};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::HtmlElement;

pub(super) fn callback() -> String {
    format!(
        "{}{}",
        window().location().origin().unwrap_or_default(),
        crate::browser::local_path("/oauth/callback")
    )
}

#[derive(Clone)]
struct Account(Value);
pub(super) fn git(id: Value) {
    Account(id).begin()
}

impl Account {
    fn title(&self) -> &'static str {
        label("Git verbinden")
    }
    fn begin(self) {
        let scope = forms::generation();
        let query = "beginGitLogin";
        let args = json!({"connectionId":self.0,"redirectUri":callback()});
        Form::new(self.title(), label("Schließen"), "", json!({}))
            .note(label("Anmeldung wird gestartet …"))
            .save();
        hide("dismiss");
        spawn_local(async move {
            let reply = post(query, args).await;
            let current = scope == forms::generation();
            match reply {
                Ok(mut data) if data[query]["id"].is_string() => {
                    let value = data[query].take();
                    if current {
                        self.observe(value)
                    } else {
                        self.cancel(&value["id"])
                    }
                }
                _ if !current => (),
                Err(error) => self.failed(&error),
                _ => self.failed(""),
            }
        })
    }

    fn cancel(&self, id: &Value) {
        let query = "cancelGitLogin";
        let args = json!({"connectionId":self.0,"loginId":id});
        spawn_local(async move {
            let _ = post(query, args).await;
        });
    }

    fn observe(self, initial: Value) {
        let id = initial["id"].clone();
        let query = "gitLogin";
        let args = json!({"connectionId":self.0,"loginId":id});
        if initial["status"] != "pending" {
            self.finished(&initial);
            return;
        }
        self.pending(&initial);
        let owner = self.clone();
        let key = id.clone();
        let finished = std::cell::Cell::new(false);
        watch::subscribe(
            query,
            args,
            move |result| {
                if finished.get() {
                    return;
                }
                let next = &result["data"][query];
                if let Some(error) = result["errors"][0]["message"].as_str() {
                    element("problem").set_text_content(Some(error));
                } else if next.is_null() || (next["id"] == key && next["status"] != "pending") {
                    finished.set(true);
                    self.finished(next);
                }
            },
            move || owner.cancel(&id),
        );
    }

    fn finished(&self, login: &Value) {
        if login["status"] != "connected" {
            self.failed(text(login, "error"));
            return;
        }
        let action = label("Fertig");
        let status = label("Verbunden. Du kannst jetzt Repositories auswählen und erstellen.");
        forms::panel().set_return_value("saved");
        Form::new(self.title(), action, "", json!({})).save();
        hide("dismiss");
        element("feedback").set_text_content(Some(status));
        let _ = element("apply").unchecked_into::<HtmlElement>().focus();
    }
    fn failed(&self, reason: &str) {
        let account = self.clone();
        Form::new(
            self.title(),
            label("Anmeldung erneut starten"),
            "",
            json!({}),
        )
        .error(if reason.is_empty() {
            label("Anmeldung abgelaufen oder abgebrochen.")
        } else {
            reason
        })
        .show(move |_| account.clone().begin());
    }

    fn pending(&self, login: &Value) {
        let code = text(login, "userCode");
        let mut form = Form::new(
            self.title(),
            label("Schließen"),
            "",
            json!({"id":login["id"]}),
        );
        form=form.note(if code.is_empty(){
            label("Auf der Anmeldeseite zustimmen. Die Zentrale erkennt die Anmeldung automatisch.")
        }else{
            label("Diesen Code auf der Anmeldeseite eingeben. Die Zentrale erkennt die Anmeldung automatisch.")
        });
        if !code.is_empty() {
            let row = append(&form.controls, "div", "");
            row.set_class_name("actions");
            append(&row, "code", code);
            forms::copy(&row, label("Code kopieren"), code);
        }
        form = form.link(
            label("Anmeldeseite öffnen ↗"),
            text(login, "verificationUrl"),
        );
        if let Some(expiry) = login["expiresAt"].as_str().filter(|s| !s.is_empty()) {
            let time = web_sys::js_sys::Date::new(&expiry.into());
            form = form.note(&format!(
                "{} {:02}:{:02}",
                label("Gültig bis"),
                time.get_hours(),
                time.get_minutes()
            ));
        }
        form.save();
        hide("dismiss");
    }
}
fn hide(id: &str) {
    element(id).unchecked_into::<HtmlElement>().set_hidden(true)
}
