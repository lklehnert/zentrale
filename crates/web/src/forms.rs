//! Native controls provide IME, autofill, keyboard navigation and a focus
//! trap over the GPUI canvas. The Rust form owns its fields and action.
use crate::browser::{post, window};
use serde_json::{Value, json};
use std::rc::Rc;
use wasm_bindgen::{JsCast, closure::Closure};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, Event, FormData, HtmlButtonElement, HtmlDialogElement, HtmlFormElement};

fn element(id: &str) -> Element {
    window().document().unwrap().get_element_by_id(id).unwrap()
}

fn panel() -> HtmlDialogElement {
    element("panel").unchecked_into()
}

fn append(parent: &Element, tag: &str, text: &str) -> Element {
    let child = window().document().unwrap().create_element(tag).unwrap();
    child.set_text_content(Some(text));
    parent.append_child(&child).unwrap();
    child
}

fn close() {
    panel().close();
    element("controls").set_text_content(None);
    element("fields")
        .unchecked_into::<HtmlFormElement>()
        .set_onsubmit(None);
}

pub fn reload(_: Value) {
    let _ = window().location().reload();
}

pub struct Form {
    action: &'static str,
    query: &'static str,
    variables: Value,
    controls: Element,
    fields: Vec<(&'static str, Vec<Value>)>,
}

impl Form {
    pub fn new(title: &str, action: &'static str, query: &'static str, variables: Value) -> Self {
        element("heading").set_text_content(Some(title));
        let controls = element("controls");
        controls.set_text_content(None);
        element("problem").set_text_content(None);
        Self {
            action,
            query,
            variables,
            controls,
            fields: Vec::new(),
        }
    }

    pub fn note(self, text: &str) -> Self {
        append(&self.controls, "p", text);
        self
    }

    pub fn field(
        mut self,
        name: &'static str,
        label: &str,
        kind: &'static str,
        value: &str,
    ) -> Self {
        let label = append(&self.controls, "label", label);
        let input = append(&label, "input", "");
        let typ = match kind {
            "current-password" | "new-password" => "password",
            "username" => "text",
            other => other,
        };
        for (attr, v) in [
            ("name", name),
            ("type", typ),
            ("value", value),
            ("required", ""),
        ] {
            input.set_attribute(attr, v).unwrap();
        }
        if kind == "search" {
            input.remove_attribute("required").unwrap();
        }
        let autocomplete = match kind {
            "current-password" | "new-password" | "username" | "email" => kind,
            _ => "off",
        };
        input.set_attribute("autocomplete", autocomplete).unwrap();
        self.fields.push((name, Vec::new()));
        self
    }

    pub fn select(
        mut self,
        name: &'static str,
        label: &str,
        options: impl IntoIterator<Item = (String, Value)>,
        current: &Value,
    ) -> Self {
        let control = append(&append(&self.controls, "label", label), "select", "");
        control.set_attribute("name", name).unwrap();
        control.set_attribute("required", "").unwrap();
        let mut values = Vec::new();
        for (text, value) in options {
            let item = append(&control, "option", &text);
            item.set_attribute("value", &values.len().to_string())
                .unwrap();
            if value == *current {
                item.set_attribute("selected", "").unwrap()
            }
            values.push(value);
        }
        self.fields.push((name, values));
        self
    }

    pub fn multiline(mut self, name: &'static str, label: &str, value: &str) -> Self {
        let control = append(&append(&self.controls, "label", label), "textarea", value);
        control.set_attribute("name", name).unwrap();
        control.set_attribute("rows", "7").unwrap();
        self.fields.push((name, Vec::new()));
        self
    }

    pub fn identity(self, current: &Value) -> Self {
        self.field(
            "identity.name",
            "Git-Name",
            "text",
            current["name"].as_str().unwrap_or(""),
        )
        .field(
            "identity.email",
            "Git-E-Mail",
            "email",
            current["email"].as_str().unwrap_or(""),
        )
    }

    fn values(&self) -> Result<Value, String> {
        let data = FormData::new_with_form(&element("fields").unchecked_into()).unwrap();
        let mut args = self.variables.clone();
        for &(name, ref options) in &self.fields {
            let raw = data.get(name).as_string().unwrap_or_default();
            let value = if options.is_empty() {
                Value::String(raw)
            } else {
                raw.parse::<usize>()
                    .ok()
                    .and_then(|i| options.get(i))
                    .ok_or("Bitte eine Option auswählen.")?
                    .clone()
            };
            if name == "confirm" {
                if args["password"] != value {
                    return Err("Die Passwörter stimmen nicht überein.".into());
                }
            } else if let Some((parent, field)) = name.split_once('.') {
                args[parent][field] = value;
            } else {
                args[name] = value;
            }
        }
        Ok(args)
    }

    pub fn save(self) {
        self.show(|_| {});
    }

    pub fn show(self, done: impl Fn(Value) + 'static) {
        let login = window().document().unwrap().body().unwrap().class_name() == "login";
        let dismiss: HtmlButtonElement = element("dismiss").unchecked_into();
        dismiss.set_hidden(login);
        let cancel = Closure::<dyn Fn()>::new(close);
        dismiss.set_onclick(Some(cancel.into_js_value().unchecked_ref()));
        let escape = Closure::<dyn Fn(Event)>::new(move |e: Event| {
            e.prevent_default();
            if !login
                && !element("apply")
                    .unchecked_into::<HtmlButtonElement>()
                    .disabled()
            {
                close()
            }
        });
        panel().set_oncancel(Some(escape.into_js_value().unchecked_ref()));
        let button: HtmlButtonElement = element("apply").unchecked_into();
        button.set_text_content(Some(self.action));
        let done = Rc::new(done);
        let submit = Closure::<dyn Fn(Event)>::new(move |e: Event| {
            e.prevent_default();
            if button.disabled() {
                return;
            }
            let args = match self.values() {
                Ok(args) => args,
                Err(error) => {
                    element("problem").set_text_content(Some(&error));
                    return;
                }
            };
            element("problem").set_text_content(None);
            button.set_disabled(true);
            dismiss.set_disabled(true);
            let query = self.query;
            let (button, dismiss, done) = (button.clone(), dismiss.clone(), done.clone());
            spawn_local(async move {
                let reply = if query.is_empty() {
                    Ok(args)
                } else {
                    post(query, args).await
                };
                button.set_disabled(false);
                dismiss.set_disabled(false);
                match reply {
                    Ok(data) => {
                        close();
                        done(data)
                    }
                    Err(error) => element("problem").set_text_content(Some(&error)),
                }
            });
        });
        element("fields")
            .unchecked_into::<HtmlFormElement>()
            .set_onsubmit(Some(submit.into_js_value().unchecked_ref()));
        let _ = panel().show_modal();
    }
}

pub async fn account() -> Option<Value> {
    let result = post(
        "{status{needsSetup authenticated oidc user{id username role canCreateProjects}}}",
        json!({}),
    )
    .await;
    if let Ok(data) = &result
        && data["status"]["authenticated"] == true
    {
        return Some(data["status"]["user"].clone());
    }
    window()
        .document()
        .unwrap()
        .body()
        .unwrap()
        .set_class_name("login");
    let status = match result {
        Err(err) => {
            Form::new("Zentrale", "Erneut versuchen", "", json!({}))
                .note(&err)
                .show(reload);
            return None;
        }
        Ok(data) => data["status"].clone(),
    };
    if status["oidc"] == true {
        let _ = window().location().replace("/auth/oidc/start");
        return None;
    }
    let setup = status["needsSetup"] == true;
    let mut form=if setup {
        Form::new("Zentrale einrichten","Konto erstellen",
        "mutation($username:String!,$password:String!,$identity:CommitIdentityInput!){setup(username:$username,password:$password,commitIdentity:$identity)}",json!({}))
    }else{
        Form::new("Zentrale","Anmelden",
        "mutation($username:String!,$password:String!){login(username:$username,password:$password)}",json!({}))
    }.field("username","Benutzername","username","admin");
    form = if setup {
        form.field(
            "password",
            "Passwort (mindestens 10 Bytes)",
            "new-password",
            "",
        )
        .field("confirm", "Passwort wiederholen", "new-password", "")
        .identity(&Value::Null)
    } else {
        form.field("password", "Passwort", "current-password", "")
    };
    form.show(reload);
    None
}

pub fn load(query: &'static str, args: Value, open: impl FnOnce(Value) + 'static) {
    let location = crate::browser::location();
    spawn_local(async move {
        let result = post(query, args).await;
        if location != crate::browser::location() || panel().open() {
            return;
        }
        match result {
            Ok(data) => open(data),
            Err(error) => Form::new("Anfrage fehlgeschlagen", "Schließen", "", json!({}))
                .note(&error)
                .save(),
        }
    })
}

pub fn text<'a>(item: &'a Value, key: &str) -> &'a str {
    item[key].as_str().unwrap_or_default()
}

pub fn rows<'a>(data: &'a Value, key: &str) -> &'a [Value] {
    data[key].as_array().map_or(&[], Vec::as_slice)
}
