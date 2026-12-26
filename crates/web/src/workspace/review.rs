//! One working-tree snapshot for each review. File fetches are scoped to
//! the current selection. Each write names the exact revision the user saw.
pub(super) mod diff;
mod feedback;
use super::*;
use crate::browser::request_json;
use forms::{append, element, rows, text};
use std::cell::RefCell;
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    Element, HtmlButtonElement, HtmlInputElement, HtmlSelectElement, KeyboardEvent, UrlSearchParams,
};

impl Workspace {
    pub(super) fn review(&mut self) {
        if let Some(a) = &self.chat.agent {
            if a.project_id.is_empty() && !self.chat.imported {
                return proposals(a.id.clone());
            }
            open(
                &a.id,
                !a.project_id.is_empty() && self.chat.can_write(),
                self.chat.can_write() && a.role == "main",
            );
        }
    }
}

pub(super) fn open(id: &str, write: bool, comment: bool) {
    if !valid_id(id) {
        return actions::inspect("Git", tr("Ungültige Unterhaltung"));
    }
    let body = Form::new(tr("Änderungen"), tr("Schließen"), "", json!({})).preview("section");
    body.set_class_name("preview review");
    for id in [
        "review-bar",
        "review-tree",
        "review-notes",
        "review-actions",
    ] {
        append(&body, "div", "").set_id(id);
    }
    let notes = comment.then(|| feedback::Notes::new(id));
    let state = Rc::new(Review {
        url: format!("/workspace-changes/{id}"),
        write,
        notes,
        ..Default::default()
    });
    state.refresh(None);
}

#[derive(Default)]
struct Review {
    url: String,
    write: bool,
    notes: Option<Rc<feedback::Notes>>,
    data: RefCell<Value>,
    patches: RefCell<HashMap<String, Value>>,
    repository: RefCell<String>,
    selected: RefCell<String>,
    message: RefCell<String>,
}

fn busy(lock: bool) {
    for name in ["apply", "dismiss"] {
        element(name)
            .unchecked_into::<HtmlButtonElement>()
            .set_disabled(lock);
    }
    element("controls")
        .unchecked_into::<web_sys::HtmlElement>()
        .set_inert(lock);
}

fn clear(id: &str) -> Element {
    let e = element(id);
    e.set_text_content(None);
    e
}

fn input(parent: &Element, title: &str) -> HtmlInputElement {
    let field: HtmlInputElement = append(parent, "input", "").unchecked_into();
    field.set_placeholder(title);
    field.set_attribute("aria-label", title).unwrap();
    field
}

fn query(url: &str, key: &str, path: &str) -> String {
    let params = UrlSearchParams::new().unwrap();
    params.set(key, path);
    format!("{url}?{}", params.to_string())
}

impl Review {
    fn refresh(self: &Rc<Self>, request: Option<Value>) {
        let generation = forms::generation();
        let state = self.clone();
        forms::clear_feedback();
        if let Ok(Some(status)) = element("review-tree").query_selector("[data-fetch]") {
            let _ = status.remove_attribute("data-fetch");
        }
        let url = if request.is_some() {
            self.url.clone()
        } else {
            query(&self.url, "selected", &self.selected.borrow())
        };
        let body = request
            .as_ref()
            .map_or(JsValue::UNDEFINED, |v| JsValue::from_str(&v.to_string()));
        let action = request.as_ref().map(|r| text(r, "action"));
        let (progress, success) = match action {
            Some("push") => (tr("Push läuft …"), tr("Push abgeschlossen.")),
            Some("commit") => (tr("Commit läuft …"), tr("Commit erstellt.")),
            _ => (tr("Arbeitsordner wird gelesen …"), ""),
        };
        element("feedback").set_text_content(Some(progress));
        if request.is_some() {
            busy(true);
        } else {
            element("controls")
                .unchecked_into::<web_sys::HtmlElement>()
                .set_inert(true);
        }
        let missing = action.is_none()
            && !self.selected.borrow().is_empty()
            && self
                .patches
                .borrow()
                .get(&*self.selected.borrow())
                .is_some_and(Value::is_null);
        spawn_local(async move {
            let reply = request_json(&url, "application/json", &body).await;
            if generation != forms::generation() {
                return;
            }
            busy(false);
            element("feedback").set_text_content(None);
            let mut data = match reply {
                Ok(data) => data,
                Err(err) => {
                    if request.is_some() {
                        state.refresh(None);
                    } else if state.data.borrow().is_null() {
                        Form::button(
                            &clear("review-bar"),
                            crate::appearance::variant("Erneut versuchen", "Retry"),
                            move || state.refresh(None),
                        );
                    }
                    element("problem").set_text_content(Some(&err));
                    return;
                }
            };
            if request.is_some() {
                element("feedback").set_text_content(Some(success));
                if request.as_ref().is_some_and(|r| r["action"] == "commit") {
                    state.message.borrow_mut().clear();
                }
            }
            let mut patches = HashMap::new();
            for diff in data["diffs"].take().as_array().into_iter().flatten() {
                patches.insert(text(diff, "path").to_owned(), diff.clone());
            }
            if missing
                && rows(&data, "files")
                    .iter()
                    .any(|f| text(f, "path") == *state.selected.borrow())
            {
                patches
                    .entry(state.selected.borrow().clone())
                    .or_insert(Value::Null);
            }
            state.patches.replace(patches);
            state.data.replace(data);
            state.render();
        })
    }

    fn render(self: &Rc<Self>) {
        let bar = clear("review-bar");
        let body = clear("review-tree");
        let actions = clear("review-actions");
        let state = self.clone();
        Form::button(&bar, tr("Aktualisieren"), move || state.refresh(None));
        let data = self.data.borrow();
        let repos = rows(&data, "repositories");
        let Some(repo) = repos
            .iter()
            .find(|r| text(r, "path") == *self.repository.borrow())
            .or_else(|| {
                repos
                    .iter()
                    .find(|r| r["path"] == data["files"][0]["repository"])
            })
            .or_else(|| repos.first())
        else {
            append(&body, "p", tr("Keine Git-Änderungen im Arbeitsbaum."));
            return;
        };
        self.repository.replace(text(repo, "path").into());
        if repos.len() > 1 {
            let select: HtmlSelectElement = append(&bar, "select", "").unchecked_into();
            select.set_attribute("aria-label", "Repository").unwrap();
            for entry in repos {
                let name = text(entry, "path");
                append(
                    &select,
                    "option",
                    if name == "." {
                        tr("Arbeitsordner")
                    } else {
                        name
                    },
                )
                .set_attribute("value", name)
                .unwrap();
            }
            select.set_value(text(repo, "path"));
            let state = self.clone();
            let change = Closure::<dyn Fn(web_sys::Event)>::new(move |e: web_sys::Event| {
                state.repository.replace(
                    e.target()
                        .unwrap()
                        .unchecked_into::<HtmlSelectElement>()
                        .value(),
                );
                state.selected.borrow_mut().clear();
                state.message.borrow_mut().clear();
                forms::clear_feedback();
                state.render();
            });
            select.set_onchange(Some(change.into_js_value().unchecked_ref()));
        }
        let branch = text(repo, "branch");
        append(
            &bar,
            "strong",
            if branch.is_empty() {
                tr("Kein Branch ausgecheckt")
            } else {
                branch
            },
        );
        let mut files = rows(&data, "files")
            .iter()
            .filter(|f| f["repository"] == repo["path"])
            .collect::<Vec<_>>();
        files.sort_by_key(|file| text(file, "path"));
        if data["truncated"] == true {
            append(&bar, "em", tr("Die Git-Dateiliste wurde gekürzt."));
        }
        if files.is_empty() {
            append(&body, "p", tr("Keine Git-Änderungen im Arbeitsbaum."));
        } else {
            self.files(&body, &files);
        }
        if self.write && !branch.is_empty() {
            self.actions(
                &actions,
                repo,
                !files.is_empty() && data["truncated"] != true,
            );
        }
    }

    fn actions(self: &Rc<Self>, host: &Element, repo: &Value, dirty: bool) {
        let run = |action: &'static str| {
            let state = self.clone();
            let repo = repo.clone();
            move || {
                let message = state.message.borrow();
                let message = if action == "commit" {
                    message.trim()
                } else {
                    ""
                };
                let request = json!({"action":action,"message":message,"repository":repo["path"],"revision":repo["revision"]});
                match zentrale_engine::access::review(&request, state.write) {
                    Ok(()) => state.refresh(Some(request)),
                    Err(err) => element("problem").set_text_content(Some(err)),
                }
            }
        };
        if dirty {
            let field = input(host, tr("Commit-Nachricht"));
            field.set_max_length(1000);
            field.set_value(&self.message.borrow());
            let save = Form::button(host, tr("Alle Änderungen committen"), run("commit"));
            save.set_disabled(field.value().trim().is_empty());
            let state = self.clone();
            let enter = save.clone();
            let update = Closure::<dyn Fn(web_sys::Event)>::new(move |e: web_sys::Event| {
                let value = e
                    .target()
                    .unwrap()
                    .unchecked_into::<HtmlInputElement>()
                    .value();
                save.set_disabled(value.trim().is_empty());
                state.message.replace(value);
            });
            field.set_oninput(Some(update.into_js_value().unchecked_ref()));
            let key = Closure::<dyn Fn(KeyboardEvent)>::new(move |e: KeyboardEvent| {
                if e.key() == "Enter" && !e.is_composing() {
                    e.prevent_default();
                    enter.click()
                }
            });
            field.set_onkeydown(Some(key.into_js_value().unchecked_ref()));
        }
        let target = text(repo, "pushTarget");
        if !target.is_empty() {
            let label = tr("{target} pushen").replace("{target}", target);
            Form::button(host, &label, run("push")).set_disabled(repo["canPush"] != true);
        }
    }

    fn files(self: &Rc<Self>, body: &Element, files: &[&Value]) {
        let sidebar = append(body, "aside", "");
        let mobile = Form::button(&element("review-bar"), tr("Dateiliste"), || {
            let _ = element("review-tree").toggle_attribute("data-open");
        });
        mobile.set_id("review-toggle");
        let search = input(&sidebar, tr("Dateien filtern"));
        search.set_type("search");
        search.set_hidden(files.len() <= 8);
        let list = append(&sidebar, "div", "");
        list.set_attribute("role", "listbox").unwrap();
        list.set_attribute("aria-label", tr("Dateien")).unwrap();
        let main = append(body, "section", "");
        main.set_id("review-file");
        let selected = self.selected.borrow().clone();
        let first = files
            .iter()
            .find(|f| f["path"] == selected)
            .or_else(|| {
                files
                    .iter()
                    .find(|f| self.patches.borrow().contains_key(text(f, "path")))
            })
            .unwrap_or(&files[0]);
        for file in files {
            let path = text(file, "path");
            let state = self.clone();
            let name = path.to_string();
            let b = Form::button(&list, "", move || {
                element("review-tree")
                    .remove_attribute("data-open")
                    .unwrap();
                state.select(&name);
            });
            b.set_attribute("role", "option").unwrap();
            b.set_attribute("aria-label", path).unwrap();
            if let Some((_, ext)) = path
                .rsplit_once('.')
                .filter(|(_, ext)| ext.len() <= 5 && !ext.contains('/'))
            {
                let ext = ext.to_ascii_uppercase();
                let mark = match ext.as_str() {
                    "PY" | "PYI" => "Py",
                    "GO" => "Go",
                    "RS" => "Rs",
                    "TEX" => "TeX",
                    "JAVA" => "Ja",
                    "KT" => "Kt",
                    "CPP" | "HPP" => "C++",
                    "CS" => "C#",
                    "RB" => "Rb",
                    "SWIFT" => "Sw",
                    "JSX" | "MJS" | "CJS" => "JS",
                    "TSX" => "TS",
                    _ => &ext,
                };
                append(&b, "small", mark);
            }
            append(&b, "span", path);
            let patches = self.patches.borrow();
            let patch = patches.get(path).unwrap_or(&Value::Null);
            let stats = if file["stats"].is_object() {
                &file["stats"]
            } else {
                patch
            };
            let caption = if stats["binary"] == true || patch["notice"] == "binary" {
                tr("Binärdatei").to_owned()
            } else if stats["added"].is_number()
                && stats["truncated"] != true
                && text(stats, "notice").is_empty()
            {
                format!("+{} −{}", stats["added"], stats["removed"])
            } else {
                text(file, "status").trim().into()
            };
            append(&b, "strong", &caption);
        }
        let filter = Closure::<dyn Fn(web_sys::Event)>::new(move |e: web_sys::Event| {
            let needle = e
                .target()
                .unwrap()
                .unchecked_into::<HtmlInputElement>()
                .value()
                .trim()
                .to_lowercase();
            let buttons = list.children();
            for i in 0..buttons.length() {
                let b = buttons.item(i).unwrap();
                let show = b
                    .get_attribute("aria-label")
                    .unwrap()
                    .to_lowercase()
                    .contains(&needle);
                b.unchecked_into::<HtmlButtonElement>().set_hidden(!show);
            }
        });
        search.set_oninput(Some(filter.into_js_value().unchecked_ref()));
        let keys = Closure::<dyn Fn(KeyboardEvent)>::new(move |event: KeyboardEvent| {
            let key = event.key();
            if !matches!(
                key.as_str(),
                "ArrowDown" | "ArrowUp" | "Home" | "End" | "Enter"
            ) {
                return;
            }
            event.prevent_default();
            let Some(target) = event.target().and_then(|e| e.dyn_into::<Element>().ok()) else {
                return;
            };
            let options = element("review-tree")
                .query_selector_all("[role=option]:not([hidden])")
                .unwrap();
            let Some(last) = options.length().checked_sub(1) else {
                return;
            };
            let index = (0..=last).find(|i| {
                options
                    .get(*i)
                    .is_some_and(|n| n.is_same_node(Some(&target)))
            });
            let next = match key.as_str() {
                "Home" => 0,
                "End" => last,
                "ArrowUp" => index.map_or(last, |i| i.saturating_sub(1)),
                "ArrowDown" => index.map_or(0, |i| (i + 1).min(last)),
                _ => index.unwrap_or_default(),
            };
            let b: HtmlButtonElement = options.get(next).unwrap().unchecked_into();
            let _ = b.focus();
            if key == "Enter" {
                b.click();
            }
        });
        sidebar
            .unchecked_into::<web_sys::HtmlElement>()
            .set_onkeydown(Some(keys.into_js_value().unchecked_ref()));
        self.select(text(first, "path"));
    }

    fn select(self: &Rc<Self>, path: &str) {
        self.selected.replace(path.into());
        let target = clear("review-file");
        let options = element("review-tree")
            .query_selector_all("[role=option]")
            .unwrap();
        for i in 0..options.length() {
            let item: Element = options.get(i).unwrap().unchecked_into();
            let selected = item.get_attribute("aria-label").as_deref() == Some(path);
            item.set_attribute("aria-selected", if selected { "true" } else { "false" })
                .unwrap();
        }
        append(&target, "h2", path);
        let body = append(&target, "div", "");
        if let Some(patch) = self.patches.borrow().get(path) {
            if patch.is_null() {
                append(&body, "p", tr("Der Git-Diff konnte nicht geladen werden."));
            } else {
                self.patch(&body, patch);
            }
            return;
        }
        body.set_attribute("data-fetch", "").unwrap();
        append(&body, "p", tr("Änderungen werden geladen …"));
        let url = query(&self.url, "path", path);
        let state = self.clone();
        let path = path.to_owned();
        spawn_local(async move {
            let reply = request_json(&url, "application/json", &JsValue::UNDEFINED).await;
            if !body.is_connected() || !body.has_attribute("data-fetch") {
                return;
            }
            let _ = body.remove_attribute("data-fetch");
            body.set_text_content(None);
            match reply {
                Ok(mut data) if data["diff"]["path"] == path => {
                    let patch = data["diff"].take();
                    state.patch(&body, &patch);
                    state.patches.borrow_mut().insert(path, patch);
                }
                Ok(_) => {
                    // A vanished file can trigger one snapshot reload, never a polling loop.
                    state.patches.borrow_mut().insert(path, Value::Null);
                    state.refresh(None);
                }
                Err(error) => {
                    append(&body, "p", &error);
                }
            }
        });
    }

    fn patch(&self, body: &Element, patch: &Value) {
        diff::show(
            body,
            patch,
            self.notes.as_ref().map(|notes| notes.callback(patch)),
        );
    }
}

fn proposals(id: String) {
    forms::load("repositoryChanges", json!({"id":id}), move |data| {
        let changes = rows(&data, "repositoryChanges");
        let title = tr("Git-Änderungen prüfen");
        if changes.is_empty() {
            return actions::inspect(title, tr("Es liegen keine Änderungsvorschläge vor."));
        }
        let review = move |change: Value| {
            let writable = change["writable"] == true;
            let form = if writable {
                Form::new(
                    title,
                    tr("Auf neuen Branch pushen"),
                    "publishRepositoryChange",
                    json!({"id":id,"change":change["id"],"url":change["url"],"branch":change["branch"]}),
                )
            } else {
                Form::new(title, tr("Schließen"), "", json!({}))
                    .note(tr("Diese Quelle ist schreibgeschützt."))
            };
            let review = append(&form.controls, "section", "");
            review.set_class_name("git-review");
            append(&review, "strong", text(&change, "url"));
            if writable {
                append(&review, "code", text(&change, "branch"));
            }
            diff::show(&review, &change, None);
            let details = append(&review, "details", "");
            append(&details, "summary", tr("Technische Details"));
            append(&details, "code", text(&change, "base"));
            append(&details, "pre", text(&change, "patch")).set_class_name("patch");
            if writable {
                form.field("message", tr("Commit-Nachricht"), "text", "")
                    .show(|reply| {
                        let result = &reply["publishRepositoryChange"];
                        actions::inspect(
                            tr("Push abgeschlossen."),
                            &format!("{} · {}", text(result, "branch"), text(result, "commit")),
                        )
                    })
            } else {
                form.save()
            }
        };
        if changes.len() == 1 {
            return review(changes[0].clone());
        }
        let options = changes.iter().map(|c| {
            (
                format!("{} · {}", text(c, "url"), text(c, "branch")),
                c.clone(),
            )
        });
        Form::new(title, tr("Weiter"), "", json!({})).choose(
            tr("Änderungsvorschlag"),
            options,
            review,
        )
    });
}
