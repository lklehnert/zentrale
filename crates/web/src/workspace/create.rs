//! Shared placement and source controls.
use super::*;
use forms::text;

pub(super) const NO_MACHINE: &str = "Für diese Unterhaltung ist keine MicroVM verfügbar.";

pub(super) fn locations(data: &Value) -> Vec<(String, Value)> {
    let mut options = settings::targets(data);
    if data["local"] == true {
        options.insert(0, (tr("Zentrale-Server").into(), json!("")));
    }
    options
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
