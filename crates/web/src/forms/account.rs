//! Credentials only live in the active sign-in form. The account editor
//! reconciles incoming identity updates with the current draft.
use super::*;
use std::cell::RefCell;
use web_sys::{HtmlElement, HtmlInputElement};
use zentrale_engine::config;

pub const IDENTITY: &str = "{commitIdentity{name email}}";
const SAVE: &str = "mutation($input:CommitIdentityInput!){setCommitIdentity(input:$input)}";
const SETUP: &str = "mutation($username:String!,$password:String!,$identity:CommitIdentityInput!){setup(username:$username,password:$password,commitIdentity:$identity)}";
const LOGIN: &str =
    "mutation($username:String!,$password:String!){login(username:$username,password:$password)}";

fn field(name: &str) -> HtmlInputElement {
    element("controls")
        .query_selector(&format!("input[name='{name}']"))
        .unwrap()
        .unwrap()
        .unchecked_into()
}

fn identity(form: Form, saved: &Value) -> Form {
    let form = form
        .note(label(
            "Agenten verwenden diesen Namen und diese E-Mail-Adresse für Git-Commits.",
            "Agents use this name and email address for Git commits.",
        ))
        .field(
            "identity.name",
            label("Name für Commits", "Commit name"),
            "text",
            text(saved, "name"),
        )
        .field(
            "identity.email",
            label("E-Mail für Commits", "Commit email"),
            "email",
            text(saved, "email"),
        );
    let name = field("identity.name");
    name.set_max_length(200);
    name.set_autocomplete("name");
    name.set_placeholder(label("z. B. Entwicklungsteam", "e.g. Development team"));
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
            "commit name must contain 1–200 characters without line breaks or angle brackets" => {
                (
                    "identity.name",
                    label(
                        "Einen Commit-Namen mit 1–200 Zeichen ohne spitze Klammern oder Zeilenumbrüche eingeben.",
                        "Enter a commit name of 1–200 characters without line breaks or angle brackets.",
                    ),
                )
            }
            "commit email must be a valid email address" => (
                "identity.email",
                label(
                    "Eine gültige E-Mail-Adresse für Commits eingeben.",
                    "Enter a valid commit email address.",
                ),
            ),
            "invalid username or password" => (
                "password",
                label(
                    "Benutzername oder Passwort falsch.",
                    "Incorrect username or password.",
                ),
            ),
            "invalid password" => (
                "password",
                label(
                    "Falsches Passwort. Erneut versuchen.",
                    "Incorrect password. Try again.",
                ),
            ),
            "password must contain 10–1024 bytes" => (
                "password",
                label(
                    "Das Passwort muss 10–1024 Bytes lang sein.",
                    "Use a password of 10–1024 bytes.",
                ),
            ),
            "too many login attempts; retry in one minute" => (
                "",
                label(
                    "Zu viele Anmeldeversuche. Bitte in einer Minute erneut versuchen.",
                    "Too many attempts. Try again in one minute.",
                ),
            ),
            s if s.starts_with("username must contain") => (
                "username",
                label(
                    "Benutzername mit 1–64 Zeichen, beginnend mit einem Buchstaben oder einer Zahl. Erlaubt sind auch Punkt, Bindestrich und Unterstrich.",
                    "Use 1–64 letters, numbers, dots, dashes or underscores, starting with a letter or number.",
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
            let _ = input.focus();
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
    element("controls")
        .set_attribute("data-step", if author { "author" } else { "access" })
        .unwrap();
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
        label(
            "Schritt 2 von 2 · Git-Identität",
            "Step 2 of 2 · Git identity",
        )
    } else {
        label("Zentrale einrichten", "Set up Zentrale")
    }));
    element("apply").set_text_content(Some(if author {
        label("Einrichtung abschließen", "Complete setup")
    } else {
        label("Weiter", "Continue")
    }));
    let _ = field(if author { "identity.name" } else { "password" }).focus();
}

pub fn authenticate(setup: bool, done: impl Fn(Value) + 'static) {
    let title = if setup {
        label("Zentrale einrichten", "Set up Zentrale")
    } else {
        label("Anmelden", "Sign in")
    };
    let query = if setup { SETUP } else { LOGIN };
    let mut form = Form::new(title, label("Anmelden", "Sign in"), query, json!({}))
        .field(
            "username",
            label("Benutzername", "Username"),
            "username",
            "admin",
        )
        .field(
            "password",
            label("Passwort", "Password"),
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
        form = form
            .note(label(
                "Schritt 1 von 2 · Passwort mit mindestens 10 Bytes wählen.",
                "Step 1 of 2 · Choose a password of at least 10 bytes.",
            ))
            .field(
                "confirm",
                label("Passwort wiederholen", "Confirm password"),
                "new-password",
                "",
            );
        form = identity(form, &Value::Null);
        Form::button(&form.controls, label("Zurück", "Back"), || step(false));
    }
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
                        let _ = f.focus();
                        element("problem").set_text_content(Some(label(
                            "Die Passwörter stimmen nicht überein.",
                            "The passwords do not match.",
                        )));
                    })));
                }
                if first {
                    if !config::valid_password(text(&args, "password").len()) {
                        return Ok(reject("password must contain 10–1024 bytes".into()));
                    }
                    return Ok(Submitted::Update(Box::new(|| step(true))));
                }
                Ok(match post(query, args).await {
                    Ok(data) if data[if setup { "setup" } else { "login" }] == true => {
                        Submitted::Finish(data)
                    }
                    Ok(_) => {
                        return Err(
                            label("Anmeldung nicht bestätigt.", "Sign-in not confirmed.").into(),
                        );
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
        let _ = field("password").focus();
    }
}

pub fn identity_form(saved: &Value) -> Form {
    identity(
        Form::new(
            label("Standard-Identität für Commits", "Default commit identity"),
            label("Commit-Identität speichern", "Save commit identity"),
            SAVE,
            json!({}),
        ),
        saved,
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
        element("feedback").set_text_content(
            dirty.then_some(label("Nicht gespeicherte Änderungen", "Unsaved changes")),
        );
    }
}

pub fn edit_identity(form: Form) {
    let editor = Rc::new(Editor(RefCell::new(current())));
    let discard = editor.clone();
    Form::button(&form.controls, label("Verwerfen", "Discard"), move || {
        discard.show()
    })
    .set_id("discard");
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
                        Err(label("Speichern nicht bestätigt.", "Save not confirmed.").into())
                    }
                    Ok(_) => Ok(Submitted::Update(Box::new(move || {
                        panel().set_return_value("saved");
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
    element("dismiss").set_text_content(Some(label("Schließen", "Close")));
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
