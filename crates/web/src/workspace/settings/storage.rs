use super::*;

pub(super) fn open() {
    load("agentWorkspaces", json!({}), |data| {
        let entries = forms::rows(&data, "agentWorkspaces");
        let mut form = Form::new(tr("Arbeitsverzeichnisse"), tr("Schließen"), "", json!({}));
        if entries.is_empty() {
            form = form.note(tr("Keine Arbeitsverzeichnisse vorhanden."));
            form.save();
            return;
        }
        let options = entries.iter().map(|row| {
            let machine = forms::text(row, "machine");
            let host = forms::text(row, "host");
            let name = forms::text(row, "name");
            (format!("{machine} ({host}) · {name}"), row.clone())
        });
        form.choose(tr("Arbeitsverzeichnisse"), options, details);
    });
}

fn details(row: Value) {
    load("workspaceUsage", json!({"id":row["id"]}), move |data| {
        let usage = &data["workspaceUsage"];
        let name = forms::text(&row, "name");
        let mut form =
            Form::new(name, tr("Schließen"), "", json!({})).note(forms::text(&row, "host"));
        if usage["exists"] == true {
            let size = usage["bytes"].as_u64().unwrap_or_default();
            let label = if size < 1024 * 1024 {
                format!("{:.1} KiB", size as f64 / 1024.)
            } else {
                format!("{:.1} MiB", size as f64 / (1024. * 1024.))
            };
            form = form.note(&label).secondary(tr("Arbeitsverzeichnis leeren"), move || {
                Form::new(
                    tr("Arbeitsverzeichnis leeren"),
                    tr("Löschen"),
                    "clearWorkspace",
                    json!({"id":row["id"]}),
                )
                .note(tr("Alle Arbeitsdateien dieser Unterhaltung auf der ausgewählten Maschine werden gelöscht. Der Chat bleibt erhalten."))
                .show(|_| open());
            });
        } else {
            form = form.note(tr("Das Arbeitsverzeichnis ist leer."));
        }
        form.save();
    });
}
