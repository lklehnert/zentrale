use super::*;
use web_sys::HtmlTextAreaElement;

#[derive(Default)]
pub(super) struct Notes {
    agent: String,
    classic: bool,
    entries: RefCell<Vec<(String, String, String)>>,
    receipt: RefCell<Option<(String, String)>>,
}

impl Notes {
    pub fn new(agent: &str, classic: bool) -> Rc<Self> {
        let parent = element("review-notes");
        parent
            .set_attribute("aria-label", tr("Zeilenkommentare", "Line comments"))
            .unwrap();
        append(&parent, "div", "").set_id("review-draft");
        append(&parent, "div", "").set_id("review-comments");
        Rc::new(Self {
            agent: agent.into(),
            classic,
            ..Default::default()
        })
    }

    pub fn callback(self: &Rc<Self>, patch: &Value) -> diff::Comment {
        let path = patch["path"].clone();
        let id = text(patch, "id").to_owned();
        let notes = self.clone();
        Rc::new(move |line| {
            let (side, number, title) = if line["newLine"].is_number() {
                ("new", &line["newLine"], tr("Neue Zeile", "New line"))
            } else {
                ("old", &line["oldLine"], tr("Alte Zeile", "Old line"))
            };
            let label = format!("{} · {title} {number}", path.as_str().unwrap_or_default());
            // Capture the literal line and revision now, not when sending.
            let context = format!(
                "{path} {side}:{number} · diff {id}\nReviewed line: {}",
                line["text"]
            );
            notes.draft(label, context);
        })
    }

    fn draft(self: &Rc<Self>, label: String, context: String) {
        let host = element("review-draft");
        if let Ok(Some(existing)) = host.query_selector("textarea") {
            let existing: HtmlTextAreaElement = existing.unchecked_into();
            if !existing.value().trim().is_empty() {
                let _ = existing.focus();
                return;
            }
        }
        host.set_text_content(None);
        let area: HtmlTextAreaElement =
            append(&append(&host, "label", &label), "textarea", "").unchecked_into();
        area.set_placeholder(tr("Zeile kommentieren …", "Comment on line …"));
        area.set_rows(2);
        let _ = area.focus();
        let state = self.clone();
        Form::button(&host, tr("Abbrechen", "Cancel"), move || {
            clear("review-draft");
            state.render();
        });
        let state = self.clone();
        Form::button(
            &host,
            tr("Kommentar hinzufügen", "Add comment"),
            move || {
                let value = area.value();
                if value.trim().is_empty() {
                    let _ = area.focus();
                    return;
                }
                state
                    .entries
                    .borrow_mut()
                    .push((label.clone(), context.clone(), value));
                clear("review-draft");
                state.render();
            },
        );
        self.render();
    }

    fn render(self: &Rc<Self>) {
        let host = clear("review-comments");
        let entries = self.entries.borrow();
        if entries.is_empty() {
            return;
        }
        let count = match entries.len() {
            1 => tr("1 Kommentar", "1 comment").to_owned(),
            n => format!("{n} {}", tr("Kommentare", "comments")),
        };
        append(&host, "strong", &count);
        let list = append(&host, "ul", "");
        list.set_attribute(
            "aria-label",
            tr("Vorgemerkte Kommentare", "Pending comments"),
        )
        .unwrap();
        for (i, (label, _, text)) in entries.iter().enumerate() {
            let row = append(&list, "li", "");
            append(&row, "p", &format!("{label}\n{text}"));
            let state = self.clone();
            Form::button(&row, "×", move || {
                state.entries.borrow_mut().remove(i);
                state.render();
            })
            .set_attribute("aria-label", tr("Kommentar entfernen", "Remove comment"))
            .unwrap();
        }
        let state = self.clone();
        Form::button(
            &host,
            tr("Review als Nachricht senden", "Send review as message"),
            move || state.send(),
        )
        .set_disabled(element("review-draft").child_element_count() != 0);
    }

    fn send(&self) {
        let mut message =
            "Review feedback (line numbers refer to the reviewed diff snapshots):\n".to_string();
        for (_, context, comment) in self.entries.borrow().iter() {
            message.push_str(&format!("\n{context}\n{comment}\n"));
        }
        if self.classic {
            forms::panel().set_return_value(&message);
            forms::close();
            return;
        }
        let mut saved = self.receipt.borrow_mut();
        if !saved.as_ref().is_some_and(|(text, _)| text == &message) {
            match receipt_id() {
                Ok(id) => *saved = Some((message.clone(), id)),
                Err(err) => {
                    element("problem").set_text_content(Some(&err));
                    return;
                }
            }
        }
        let id = saved.as_ref().unwrap().1.clone();
        if let Err(err) = zentrale_engine::receipt::admit(&id, "queue", &message, 0) {
            element("problem").set_text_content(Some(err));
            return;
        }
        let args =
            json!({"agentId":self.agent,"id":id,"text":message,"mode":"queue","attachmentIds":[]});
        let generation = forms::generation();
        forms::clear_feedback();
        busy(true);
        spawn_local(async move {
            let result = crate::browser::post(SUBMIT, args).await;
            if generation != forms::generation() {
                return;
            }
            busy(false);
            match result {
                Ok(data) if data["submitInput"]["id"] == id => forms::close(),
                Ok(_) => element("problem").set_text_content(Some(tr(
                    "Keine Bestätigung erhalten.",
                    "No confirmation received.",
                ))),
                Err(err) => element("problem").set_text_content(Some(&err)),
            }
        })
    }
}
