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

pub(super) fn open(source: Option<String>) {
    forms::load("releasedModels", json!({}), move |data| {
        let (form, default) = if let Some(id) = source {
            let title = tr("In neuer Unterhaltung fortsetzen");
            if rows(&data, "choices").is_empty() {
                actions::inspect(title, tr("Keine Modelle für diese Auswahl verfügbar."));
                return;
            }
            let form = Form::new(title, tr("Unterhaltung starten"), CREATE, json!({"fromConversation":id}))
                .note(tr("Aus den letzten 100 Einträgen werden nur deine Nachrichten und die Antworten als Text kopiert. Wenn du eine Nachricht sendest, erhält das gewählte Modell diesen Verlauf. Das Original bleibt erhalten."));
            (form, None)
        } else {
            let form = Form::new(
                tr("Neue Unterhaltung"),
                tr("Unterhaltung starten"),
                CREATE,
                json!({}),
            );
            let form = form.check("requireVpn", tr("Nur mit VPN antworten"), false);
            (form, Some((tr("Gesprächsstandard"), Value::Null)))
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
