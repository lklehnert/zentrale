//! Git and model accounts follow the same login lifecycle. Only a manual
//! authorization code is exchanged by the browser. Device login and OAuth
//! completion arrive on the current session's read-only subscription.
use super::{Form, forms};
use crate::{
    browser::{label, post, window},
    watch,
};
use forms::{Submitted, append, element, text};
use serde_json::{Value, json};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{HtmlElement, HtmlInputElement, js_sys::Reflect};

pub(super) fn callback() -> String {
    let base = Reflect::get(&window(), &"__ZENTRALE_PREVIEW_BASE__".into())
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default();
    let prefix = if base.starts_with('/') && !base.starts_with("//") {
        base.trim_end_matches('/')
    } else {
        ""
    };
    format!(
        "{}{prefix}/oauth/callback",
        window().location().origin().unwrap_or_default()
    )
}

const POLL: &str =
    "mutation($id:String!,$code:String!){pollProviderLogin(id:$id,code:$code){id status error}}";

#[derive(Clone)]
enum Account {
    Git(Value),
    Provider(Value),
}
pub(super) fn provider(id: Value) {
    Account::Provider(id).begin()
}
pub(super) fn git(id: Value) {
    Account::Git(id).begin()
}

impl Account {
    fn title(&self) -> &'static str {
        match self {
            Self::Git(_) => label("Git verbinden", "Connect Git"),
            Self::Provider(_) => label("Provider verbinden", "Connect provider"),
        }
    }
    fn begin(self) {
        let scope = forms::generation();
        let (query, args, field) = match &self {
            Self::Git(id) => (
                "mutation($connectionId:String!,$redirectUri:String){beginGitLogin(connectionId:$connectionId,redirectUri:$redirectUri){id method status verificationUrl userCode expiresAt error}}",
                json!({"connectionId":id,"redirectUri":callback()}),
                "beginGitLogin",
            ),
            Self::Provider(id) => (
                "mutation($providerId:String!,$redirectUri:String){beginProviderLogin(providerId:$providerId,redirectUri:$redirectUri){id method status verificationUrl userCode expiresAt error}}",
                json!({"providerId":id,"redirectUri":callback()}),
                "beginProviderLogin",
            ),
        };
        Form::new(self.title(), label("Schließen", "Close"), "", json!({}))
            .note(label("Anmeldung wird gestartet …", "Starting sign-in…"))
            .save();
        hide("dismiss");
        spawn_local(async move {
            let reply = post(query, args).await;
            let current = scope == forms::generation();
            match reply {
                Ok(mut data) if data[field]["id"].is_string() => {
                    let value = data[field].take();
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
        let (query, args) = match self {
            Self::Git(account) => (
                "mutation($connectionId:String!,$loginId:String!){cancelGitLogin(connectionId:$connectionId,loginId:$loginId)}",
                json!({"connectionId":account,"loginId":id}),
            ),
            Self::Provider(_) => (
                "mutation($id:String!){cancelProviderLogin(id:$id)}",
                json!({"id":id}),
            ),
        };
        spawn_local(async move {
            let _ = post(query, args).await;
        });
    }

    fn observe(self, initial: Value) {
        let id = initial["id"].clone();
        let (query, args, field) = match &self {
            Self::Git(account) => (
                "query($connectionId:String!,$loginId:String!){gitLogin(connectionId:$connectionId,loginId:$loginId){id status error}}",
                json!({"connectionId":account,"loginId":id}),
                "gitLogin",
            ),
            Self::Provider(_) => (
                "query($id:String!){providerLogin(id:$id){id status error}}",
                json!({"id":id}),
                "providerLogin",
            ),
        };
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
                let next = &result["data"][field];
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
        let (action, status) = match self {
            Self::Git(_) => (
                label("Fertig", "Done"),
                label(
                    "Verbunden. Du kannst jetzt Repositories auswählen und erstellen.",
                    "Connected. You can now select and create repositories.",
                ),
            ),
            Self::Provider(_) => (
                label("Modelle ansehen", "View models"),
                label(
                    "Provider verbunden. Die verfügbaren Modelle werden geladen.",
                    "Provider connected. Loading available models.",
                ),
            ),
        };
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
            label("Anmeldung erneut starten", "Restart sign-in"),
            "",
            json!({}),
        )
        .error(if reason.is_empty() {
            label(
                "Anmeldung abgelaufen oder abgebrochen.",
                "Sign-in expired or cancelled.",
            )
        } else {
            reason
        })
        .show(move |_| account.clone().begin());
    }

    fn pending(&self, login: &Value) {
        let manual = matches!(self, Self::Provider(_)) && login["method"] == "browser";
        let code = text(login, "userCode");
        let mut form = Form::new(
            self.title(),
            if manual {
                label("Verbinden", "Connect")
            } else {
                label("Schließen", "Close")
            },
            "",
            json!({"id":login["id"]}),
        );
        form=form.note(if manual {
            label("Bei OpenRouter anmelden und den angezeigten Code hier einfügen.","Sign in at OpenRouter and paste the displayed code here.")
        }else if code.is_empty(){
            label("Auf der Anmeldeseite zustimmen. Die Zentrale erkennt die Anmeldung automatisch.","Approve access on the sign-in page. Zentrale detects sign-in automatically.")
        }else{
            label("Diesen Code auf der Anmeldeseite eingeben. Die Zentrale erkennt die Anmeldung automatisch.","Enter this code on the sign-in page. Zentrale detects sign-in automatically.")
        });
        if !code.is_empty() {
            let row = append(&form.controls, "div", "");
            row.set_class_name("actions");
            append(&row, "code", code);
            let value = code.to_owned();
            Form::button(&row, label("Code kopieren", "Copy code"), move || {
                let clipboard = window().navigator().clipboard();
                if clipboard.is_undefined() {
                    return;
                }
                let scope = forms::generation();
                let promise = clipboard.write_text(&value);
                spawn_local(async move {
                    let ok = JsFuture::from(promise).await.is_ok();
                    if scope == forms::generation()
                        && element("feedback")
                            .text_content()
                            .unwrap_or_default()
                            .is_empty()
                    {
                        element("feedback").set_text_content(Some(if ok {
                            label("Kopiert", "Copied")
                        } else {
                            label(
                                "Bitte den Code von Hand kopieren.",
                                "Please copy the code manually.",
                            )
                        }));
                    }
                })
            });
        }
        form = form.link(
            label("Anmeldeseite öffnen ↗", "Open sign-in page ↗"),
            text(login, "verificationUrl"),
        );
        if let Some(expiry) = login["expiresAt"].as_str().filter(|s| !s.is_empty()) {
            let time = web_sys::js_sys::Date::new(&expiry.into());
            form = form.note(&format!(
                "{} {:02}:{:02}",
                label("Gültig bis", "Valid until"),
                time.get_hours(),
                time.get_minutes()
            ));
        }
        if !manual {
            form.save();
            hide("dismiss");
            return;
        }
        let form = form.field(
            "code",
            label("Anmeldecode", "Authorization code"),
            "text",
            "",
        );
        let input: HtmlInputElement = form.control("code");
        let account = self.clone();
        form.execute(
            move |mut args, _| {
                args["code"] = json!(text(&args, "code").trim());
                let input = input.clone();
                async move {
                    let result = post(POLL, args).await?;
                    let login = &result["pollProviderLogin"];
                    if login["status"] == "pending" {
                        let _ = input.set_attribute("aria-invalid", "true");
                        return Err(text(login, "error").to_owned());
                    }
                    Ok(Submitted::Finish(login.clone()))
                }
            },
            move |data| account.finished(&data),
        );
    }
}
fn hide(id: &str) {
    element(id).unchecked_into::<HtmlElement>().set_hidden(true)
}
