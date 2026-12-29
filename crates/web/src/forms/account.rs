//! Credentials only live in the active sign-in form. The account editor
//! reconciles incoming identity updates with the current draft.
use super::*;
use std::cell::RefCell;
use web_sys::{HtmlElement, HtmlInputElement};
use zentrale_engine::config;

pub const IDENTITY: &str = "commitIdentity";
const SAVE: &str = "setCommitIdentity";
const SETUP: &str = "setup";
const LOGIN: &str = "login";

fn field(name: &str) -> HtmlInputElement {
    element("controls")
        .query_selector(&format!("input[name='{name}']"))
        .unwrap()
        .unwrap()
        .unchecked_into()
}

fn identity(form: Form, saved: &Value, setup: bool) -> Form {
    let note = append(
        &form.controls,
        "p",
        label("Agenten verwenden diesen Namen und diese E-Mail-Adresse für Git-Commits."),
    );
    if setup {
        note.set_attribute("data-setup-step", "author").unwrap();
    }
    let form = form
        .field(
            "identity.name",
            label("Name für Commits"),
            "text",
            text(saved, "name"),
        )
        .field(
            "identity.email",
            label("E-Mail für Commits"),
            "email",
            text(saved, "email"),
        );
    let name = field("identity.name");
    name.set_max_length(200);
    name.set_autocomplete("name");
    name.set_placeholder(label("z. B. Entwicklungsteam"));
    let email = field("identity.email");
    email.set_max_length(254);
    email.set_placeholder("dev@example.org");
    form
}

fn clear() {
    clear_feedback();
    if let Ok(Some(f)) = element("controls").query_selector("[aria-invalid]") {
        let _ = f.remove_attribute("aria-invalid");
    }
}

fn reject(error: String) -> Submitted {
    Submitted::Update(Box::new(move || {
        let (name, message) = match error.as_str() {
            "commit name must contain 1-200 characters without line breaks or angle brackets" => (
                "identity.name",
                label(
                    "Einen Commit-Namen mit 1-200 Zeichen ohne spitze Klammern oder Zeilenumbrüche eingeben.",
                ),
            ),
            "commit email must be a valid email address" => (
                "identity.email",
                label("Eine gültige E-Mail-Adresse für Commits eingeben."),
            ),
            "invalid username or password" => {
                ("password", label("Benutzername oder Passwort falsch."))
            }
            "invalid password" => ("password", label("Falsches Passwort. Erneut versuchen.")),
            config::PASSWORD_ERROR => (
                "password",
                label("Das Passwort muss 10-1024 Bytes lang sein."),
            ),
            "too many login attempts; retry in one minute" => (
                "",
                label("Zu viele Anmeldeversuche. Bitte in einer Minute erneut versuchen."),
            ),
            config::USERNAME_ERROR => (
                "username",
                label(
                    "Benutzername mit 1-64 Zeichen, beginnend mit einem Buchstaben oder einer Zahl. Erlaubt sind auch Punkt, Bindestrich und Unterstrich.",
                ),
            ),
            _ => ("", error.as_str()),
        };
        if !name.is_empty() {
            if matches!(name, "username" | "password")
                && element("controls").has_attribute("data-step")
            {
                step(false);
            }
            let input = field(name);
            input.set_attribute("aria-invalid", "true").unwrap();
            if !native::focus(&input) {
                let _ = input.focus();
            }
        }
        element("problem").set_text_content(Some(message));
    }))
}

fn input_events(action: impl Fn() + 'static) {
    let event = Closure::<dyn Fn()>::new(move || {
        clear();
        action()
    });
    element("controls")
        .unchecked_into::<HtmlElement>()
        .set_oninput(Some(event.into_js_value().unchecked_ref()));
}

fn step(author: bool) {
    clear();
    let controls = element("controls");
    let step = if author { "author" } else { "access" };
    controls.set_attribute("data-step", step).unwrap();
    let hints = controls.query_selector_all("[data-setup-step]").unwrap();
    for hint in (0..hints.length()).filter_map(|index| hints.item(index)) {
        let hint: HtmlElement = hint.unchecked_into();
        hint.set_hidden(hint.get_attribute("data-setup-step").as_deref() != Some(step));
    }
    for name in [
        "username",
        "password",
        "confirm",
        "identity.name",
        "identity.email",
    ] {
        let f = field(name);
        let identity = name.starts_with("identity.");
        f.set_disabled(identity && !author);
        f.parent_element()
            .unwrap()
            .unchecked_into::<HtmlElement>()
            .set_hidden(identity != author);
    }
    element("heading").set_text_content(Some(if author {
        label("Schritt 2 von 2 (Git-Identität)")
    } else {
        label("Zentrale einrichten")
    }));
    element("apply").set_text_content(Some(if author {
        label("Einrichtung abschließen")
    } else {
        label("Weiter")
    }));
    let active = field(if author { "identity.name" } else { "password" });
    if !native::focus(&active) {
        let _ = active.focus();
    }
}

pub fn authenticate(setup: bool, done: impl Fn(Value) + 'static) {
    let title = if setup {
        label("Zentrale einrichten")
    } else {
        label("Anmelden")
    };
    let query = if setup { SETUP } else { LOGIN };
    let mut form = Form::new(title, label("Anmelden"), query, json!({}))
        .field(
            "username",
            label("Benutzername"),
            "username",
            if setup { "admin" } else { "" },
        )
        .field(
            "password",
            label("Passwort"),
            if setup {
                "new-password"
            } else {
                "current-password"
            },
            "",
        );
    field("username").set_max_length(64);
    field("password").set_max_length(config::MAX_PASSWORD_BYTES as i32);
    if setup {
        append(
            &form.controls,
            "p",
            label("Schritt 1 von 2. Passwort mit mindestens 10 Bytes wählen."),
        )
        .set_attribute("data-setup-step", "access")
        .unwrap();
        form = form.field("confirm", label("Passwort wiederholen"), "new-password", "");
        form = identity(form, &Value::Null, true);
        Form::button(&form.controls, label("Zurück"), || step(false))
            .set_attribute("data-setup-step", "author")
            .unwrap();
    }
    let display = crate::appearance::current();
    let preferences = append(&form.controls, "div", "");
    preferences.set_class_name("actions");
    Form::button(
        &preferences,
        if display.english {
            "Deutsch"
        } else {
            "English"
        },
        || {
            let current = crate::appearance::current();
            crate::appearance::Display {
                english: !current.english,
                ..current
            }
            .save();
            reload(Value::Null);
        },
    );
    Form::button(
        &preferences,
        label(if display.dark { "Hell" } else { "Dunkel" }),
        || {
            let current = crate::appearance::current();
            crate::appearance::Display {
                dark: !current.dark,
                ..current
            }
            .save();
            reload(Value::Null);
        },
    );
    input_events(|| {});
    form.execute(
        move |mut args, _| {
            let first = setup
                && element("controls").get_attribute("data-step").as_deref() == Some("access");
            args.as_object_mut().unwrap().remove("confirm");
            let matches = !setup || field("confirm").value() == field("password").value();
            async move {
                if !matches {
                    return Ok(Submitted::Update(Box::new(|| {
                        step(false);
                        let f = field("confirm");
                        f.set_attribute("aria-invalid", "true").unwrap();
                        if !native::focus(&f) {
                            let _ = f.focus();
                        }
                        element("problem")
                            .set_text_content(Some(label("Die Passwörter stimmen nicht überein.")));
                    })));
                }
                if first {
                    if let Err(why) = config::username(text(&args, "username")) {
                        return Ok(reject(why.into()));
                    }
                    if !config::valid_password(text(&args, "password").len()) {
                        return Ok(reject(config::PASSWORD_ERROR.into()));
                    }
                    return Ok(Submitted::Update(Box::new(|| step(true))));
                }
                Ok(match post(query, args).await {
                    Ok(data) if data[if setup { "setup" } else { "login" }] == true => {
                        Submitted::Finish(data)
                    }
                    Ok(_) => {
                        return Err(label("Anmeldung nicht bestätigt.").into());
                    }
                    Err(err) => reject(err),
                })
            }
        },
        done,
    );
    if setup {
        step(false);
    } else {
        let _ = field("username").focus();
    }
}

pub fn identity_form(saved: &Value) -> Form {
    identity(
        Form::new(
            label("Standard-Identität für Commits"),
            label("Commit-Identität speichern"),
            SAVE,
            json!({}),
        ),
        saved,
        false,
    )
}

fn current() -> Value {
    json!({"name":field("identity.name").value(),"email":field("identity.email").value()})
}

struct Editor(RefCell<Value>);
impl Editor {
    fn show(&self) {
        let saved = self.0.borrow();
        for key in ["name", "email"] {
            field(&format!("identity.{key}")).set_value(text(&saved, key));
        }
        clear();
        self.update();
    }

    fn update(&self) {
        let dirty = current() != *self.0.borrow();
        element("apply")
            .unchecked_into::<HtmlButtonElement>()
            .set_disabled(!dirty);
        element("discard")
            .unchecked_into::<HtmlButtonElement>()
            .set_hidden(!dirty);
        element("feedback")
            .set_text_content(dirty.then_some(label("Nicht gespeicherte Änderungen")));
    }
}

pub fn edit_identity(form: Form) {
    let editor = Rc::new(Editor(RefCell::new(current())));
    let discard = editor.clone();
    Form::button(&form.controls, label("Verwerfen"), move || discard.show()).set_id("discard");
    let edit = editor.clone();
    input_events(move || {
        if !element("controls").has_attribute("inert") {
            edit.update()
        }
    });
    let state = editor.clone();
    form.execute(
        move |args, _| {
            let state = state.clone();
            let original = args["identity"].clone();
            let input = json!({
                "name": text(&original, "name").trim(),
                "email": text(&original, "email").trim(),
            });
            async move {
                match post(SAVE, json!({"input": input})).await {
                    Err(err) => Ok(reject(err)),
                    Ok(data) if data["setCommitIdentity"] != true => {
                        Err(label("Speichern nicht bestätigt.").into())
                    }
                    Ok(_) => Ok(Submitted::Update(Box::new(move || {
                        set_result("saved");
                        state.0.replace(input);
                        if current() == original {
                            state.show();
                        } else {
                            state.update();
                        }
                    }))),
                }
            }
        },
        |_| {},
    );
    editor.update();
    crate::watch::subscribe(
        IDENTITY,
        json!({}),
        move |reply| {
            let saved = &reply["data"]["commitIdentity"];
            if !saved.is_object() || element("controls").has_attribute("inert") {
                return;
            }
            let clean = current() == *editor.0.borrow();
            editor.0.replace(saved.clone());
            if clean {
                editor.show();
            } else {
                editor.update();
            }
        },
        || {},
    );
}
