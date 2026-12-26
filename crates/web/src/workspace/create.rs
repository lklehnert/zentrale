//! One model picker for a new conversation or a copy of imported text.
use super::*;
use forms::{rows, text};

const CREATE: &str = "createConversation";

impl Workspace {
    pub(super) fn continue_import(&mut self) {
        if let Some(id) = self.chat.import_source() {
            open(Some(id.to_owned()));
        }
    }
}

pub(super) const NO_MACHINE: &str = "Für diese Unterhaltung ist keine MicroVM verfügbar.";

pub(super) fn locations(data: &Value) -> Vec<(String, Value)> {
    let mut options = settings::targets(data);
    if data["local"] == true {
        options.insert(0, (tr("Zentrale-Server").into(), json!("")));
    }
    options
}

pub(super) fn choose_location(
    query: &'static str,
    title: &'static str,
    action: &'static str,
    done: impl Fn(Value) + 'static,
) {
    forms::load(query, json!({}), move |data| {
        let options = locations(&data);
        match options.as_slice() {
            [] => actions::inspect(title, tr(NO_MACHINE)),
            [(_, target)] => done(target.clone()),
            _ => Form::new(title, action, "", json!({})).choose(
                tr("Maschine oder Pool"),
                options,
                done,
            ),
        }
    });
}

pub(super) fn open(source: Option<String>) {
    forms::load("releasedModels", json!({"placement":true}), move |data| {
        let title = if source.is_some() {
            tr("In neuer Unterhaltung fortsetzen")
        } else {
            tr("Neue Unterhaltung")
        };
        let options = locations(&data);
        if options.is_empty() {
            return actions::inspect(title, tr(NO_MACHINE));
        }
        let mut args = json!({});
        if let [(_, target)] = options.as_slice() {
            args["target"] = target.clone();
        }
        if let Some(id) = &source {
            if rows(&data, "choices").is_empty() {
                actions::inspect(title, tr("Keine Modelle für diese Auswahl verfügbar."));
                return;
            }
            args["fromConversation"] = json!(id);
        }
        let mut form = Form::new(title, tr("Unterhaltung starten"), CREATE, args);
        if options.len() > 1 {
            form = form.select("target", tr("Maschine oder Pool"), options, &Value::Null);
        }
        let default = if source.is_some() {
            form = form.note(tr("Aus den letzten 100 Einträgen werden nur deine Nachrichten und die Antworten als Text kopiert. Wenn du eine Nachricht sendest, erhält das gewählte Modell diesen Verlauf. Das Original bleibt erhalten."));
            None
        } else {
            form = ui::network_select(form, Network::Direct);
            Some((tr("Gesprächsstandard"), Value::Null))
        };
        models::select_released(form, &data, default).show(|result| {
            let id = text(&result[CREATE], "id");
            if valid_id(id) {
                navigate(&Route::Chat(id.into()).path())
            }
        });
    })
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
