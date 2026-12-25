//! Optional context for a new conversation. Ordinary starts skip this dialog.
use super::*;
use crate::browser::post;
use forms::{Submitted, rows, text};
use std::cell::RefCell;

const CREATE: &str = "createConversation";

pub(super) fn open() {
    let form = Form::new(
        tr("Neue Unterhaltung"),
        tr("Unterhaltung starten"),
        CREATE,
        json!({}),
    );
    let form=form.field("githubUrl",tr("GitHub-Link (optional)"),"url?","")
            .note(tr("Öffentliches Issue oder Pull Request als Kontext. Nur deine Nachrichten erteilen Freigaben."));
    form.control::<web_sys::HtmlInputElement>("githubUrl")
        .set_max_length(512);
    let selected = Rc::new(RefCell::new(Value::Null));
    let label = model_label();
    let pick = Form::action(&form.controls, label, "model");
    pick.set_id("creation-model");
    form.execute(
        move |args, action| submit(args, action, selected.clone()),
        move |chat| {
            let id = text(&chat, "id");
            if valid_id(id) {
                navigate(&Route::Chat(id.into()).path())
            }
        },
    );
}

async fn submit(
    mut args: Value,
    action: String,
    selected: Rc<RefCell<Value>>,
) -> Result<Submitted, String> {
    if action == "model" {
        return pick_model(selected).await;
    }
    if !selected.borrow().is_null() {
        args["choice"] = selected.borrow().clone()
    }
    let mut output = post(CREATE, args).await?;
    Ok(Submitted::Finish(output["createConversation"].take()))
}

async fn pick_model(selected: Rc<RefCell<Value>>) -> Result<Submitted, String> {
    let providers = post("modelProviders", json!({})).await?;
    let available = rows(&providers, "modelProviders")
        .iter()
        .filter(|p| p["personal"] == true)
        .collect::<Vec<_>>();
    if available.is_empty() {
        return Err(tr(
            "Kein persönlicher Anbieter verfügbar. Verbinde einen Anbieter in den Einstellungen.",
        )
        .into());
    }
    let label = model_label();
    let input =
        json!({"title":label,"role":"main","providers":available,"current":*selected.borrow()});
    Ok(Submitted::Update(Box::new(move || {
        forms::child(
            move || models::choose(input),
            move |reply| {
                let Ok(v) = serde_json::from_str::<Value>(&reply) else {
                    return;
                };
                let model = text(&v["choice"], "modelId");
                if model.is_empty() {
                    return;
                }
                forms::element("creation-model")
                    .set_text_content(Some(&format!("{label} · {model}")));
                *selected.borrow_mut() = v["choice"].clone()
            },
        )
    })))
}

fn model_label() -> &'static str {
    tr("Persönliches Modell wählen")
}

pub(super) fn sources(sources: &[Value]) {
    let mut form = Form::new(tr("GitHub-Quelle"), tr("Schließen"), "", json!({})).note(tr(
        "Externer Kontext. Nur deine Nachrichten erteilen Freigaben.",
    ));
    for source in sources {
        form = form
            .link(text(source, "title"), text(source, "url"))
            .note(text(source, "description"));
    }
    form.save()
}
