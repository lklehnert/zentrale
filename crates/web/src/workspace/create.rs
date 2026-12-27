//! Continue an imported conversation with a selected model.
use super::*;
use forms::{rows, text};

const CREATE: &str = "createConversation";

impl Workspace {
    pub(super) fn continue_import(&mut self) {
        if let Some(id) = self.chat.import_source() {
            open_import(id.to_owned());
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

fn open_import(source: String) {
    forms::load("releasedModels", json!({"placement":true}), move |data| {
        let title = tr("In neuer Unterhaltung fortsetzen");
        if rows(&data, "choices").is_empty() {
            actions::inspect(title, tr("Keine Modelle für diese Auswahl verfügbar."));
            return;
        }
        let mut options = locations(&data);
        let mut args = json!({"fromConversation":source});
        if let [(_, target)] = options.as_slice() {
            args["target"] = target.clone();
        }
        let mut form = Form::new(title, tr("Unterhaltung starten"), CREATE, args);
        if options.len() > 1 {
            options.insert(0, (tr("Später auswählen").into(), json!("")));
            form = form.select("target", tr("Maschine oder Pool"), options, &json!(""));
        }
        form = form.note(tr("Verlauf und Dateien werden übernommen. Offene Eingaben warten auf deine Freigabe. Der neue Chat hat eigene Zugriffsrechte und einen eigenen SSH-Schlüssel."));
        models::select_released(form, &data, None).show(|result| {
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
