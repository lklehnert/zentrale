//! Optional context for a new conversation. Ordinary starts skip this dialog.
use super::*;
use crate::browser::{label as tr, post};
use forms::{Submitted, rows, text};
use std::cell::RefCell;

const CREATE: &str = "mutation($workspaceId:String,$name:String,$choice:ModelChoiceInput,$githubUrl:String,$separateWorktree:Boolean){
    createConversation(workspaceId:$workspaceId,name:$name,choice:$choice,githubUrl:$githubUrl,separateWorktree:$separateWorktree){id projectId}}";

pub(super) fn open(preferred: Value, classic: bool) {
    forms::load(
        "{projects(limit:500){id name archived permission operation{active}}}",
        json!({}),
        move |data| {
            let mut options = rows(&data, "projects")
                .iter()
                .filter(|w| {
                    valid_id(text(w, "id"))
                        && w["archived"] != true
                        && w["permission"] != "reader"
                        && w["operation"]["active"] != true
                })
                .map(|w| (text(w, "name").to_owned(), w["id"].clone()))
                .collect::<Vec<_>>();
            let mut form = Form::new(
                tr("Neuer Agent", "New agent"),
                tr("Unterhaltung starten", "Start conversation"),
                CREATE,
                json!({"workspaceId":""}),
            );
            let own_index = options.len() as i32;
            if !options.is_empty() {
                options.push((
                    tr("Eigenes Verzeichnis", "Dedicated directory").into(),
                    json!(""),
                ));
                let selected = if options.iter().any(|(_, v)| v == &preferred) {
                    preferred
                } else {
                    json!("")
                };
                form=form.select("workspaceId",tr("Arbeitsverzeichnis","Working directory"),options,&selected)
                .check("separateWorktree",tr("Separater Branch für diese Aufgabe","Separate branch for this task"),false)
                .note(tr("Ein eigener Branch im geteilten Verzeichnis trennt Arbeitsstände. Die Zugriffsrechte bleiben gleich.",
                    "A separate branch in a shared directory isolates changes. Access stays the same."));
            }
            let form=form.field("githubUrl",tr("GitHub-Link (optional)","GitHub link (optional)"),"url?","")
            .note(tr("Öffentliches Issue oder Pull Request als Kontext. Nur deine Nachrichten erteilen Freigaben.",
                "Attach a public issue or pull request for context. Only your messages grant approval."));
            form.control::<web_sys::HtmlInputElement>("githubUrl")
                .set_max_length(512);
            let selected = Rc::new(RefCell::new(Value::Null));
            let label = model_label();
            let pick = Form::action(&form.controls, label, "model");
            pick.set_id("creation-model");
            let choice = selected.clone();
            if let Some(directory) = form
                .controls
                .query_selector("select[name=workspaceId]")
                .ok()
                .flatten()
            {
                let select: web_sys::HtmlSelectElement = directory.unchecked_into();
                let branch = form.control::<web_sys::HtmlInputElement>("separateWorktree");
                let update = move |own: bool| {
                    branch.set_disabled(own);
                    if own {
                        branch.set_checked(false)
                    }
                    *choice.borrow_mut() = Value::Null;
                    pick.set_text_content(Some(label));
                };
                update(select.selected_index() == own_index);
                let change =
                    Closure::<dyn Fn(web_sys::Event)>::new(move |event: web_sys::Event| {
                        let item = event
                            .target()
                            .unwrap()
                            .unchecked_into::<web_sys::HtmlSelectElement>();
                        update(item.selected_index() == own_index)
                    });
                select.set_onchange(Some(change.into_js_value().unchecked_ref()));
            }
            form.execute(
                move |args, action| submit(args, action, selected.clone()),
                move |chat| {
                    let (id, group) = (text(&chat, "id"), text(&chat, "projectId"));
                    if !valid_id(id) {
                        return;
                    }
                    if classic && valid_id(group) {
                        navigate(&format!(
                            "{}&compose=1",
                            Route::Legacy(group.into(), id.into()).path()
                        ))
                    } else {
                        navigate(&Route::Chat(id.into()).path())
                    }
                },
            );
        },
    )
}

async fn submit(
    mut args: Value,
    action: String,
    selected: Rc<RefCell<Value>>,
) -> Result<Submitted, String> {
    let id = args["workspaceId"].clone();
    if action == "model" {
        return pick_model(id, selected).await;
    }
    if !selected.borrow().is_null() {
        args["choice"] = selected.borrow().clone()
    }
    if id != "" {
        args["name"] = tr("Neue Unterhaltung", "New conversation").into()
    }
    let mut output = post(CREATE, args).await?;
    let mut chat = output["createConversation"].take();
    chat["projectId"] = id;
    Ok(Submitted::Finish(chat))
}

async fn pick_model(id: Value, selected: Rc<RefCell<Value>>) -> Result<Submitted, String> {
    let providers=post("query($id:String!){modelProviders(projectId:$id,includePersonal:true){id name kind personal}}",json!({"id":id})).await?;
    let available = rows(&providers, "modelProviders")
        .iter()
        .filter(|p| p["personal"] == true)
        .collect::<Vec<_>>();
    if available.is_empty() {
        return Err(tr(
            "Kein persönlicher Anbieter verfügbar. Verbinde einen Anbieter in den Einstellungen.",
            "No personal provider available. Connect a provider in settings.",
        )
        .into());
    }
    let label = model_label();
    let input = json!({"title":label,"role":"main","projectId":id,"providers":available,"current":*selected.borrow()});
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
    tr("Persönliches Modell wählen", "Choose a personal model")
}

pub(super) fn sources(sources: &[Value]) {
    let mut form = Form::new("GitHub-Quelle", "Schließen", "", json!({}))
        .note("Externer Kontext. Nur deine Nachrichten erteilen Freigaben.");
    for source in sources {
        form = form
            .link(text(source, "title"), text(source, "url"))
            .note(text(source, "description"));
    }
    form.save()
}
