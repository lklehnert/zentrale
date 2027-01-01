use super::*;
use std::collections::BTreeMap;

const TITLE: &str = "Arbeitsverzeichnisse";

pub(super) fn open() {
    load("agentWorkspaces", json!({}), |data| {
        let entries = forms::rows(&data, "agentWorkspaces");
        if entries.is_empty() {
            Form::new(tr(TITLE), tr("Schließen"), "", json!({}))
                .settings_page()
                .note(tr("Keine Arbeitsverzeichnisse vorhanden."))
                .save();
            return;
        }
        let mut groups = BTreeMap::<_, Vec<Value>>::new();
        for row in entries {
            groups
                .entry(forms::text(row, "member"))
                .or_default()
                .push(row.clone());
        }
        if groups.len() == 1 {
            machine(groups.into_values().next().unwrap(), false);
            return;
        }
        let mut options = groups
            .into_values()
            .map(|rows| (machine_name(&rows[0]), Value::Array(rows)))
            .collect::<Vec<_>>();
        options.sort_by(|a, b| a.0.cmp(&b.0));
        Form::new(tr(TITLE), tr("Öffnen"), "", json!({}))
            .settings_page()
            .choose(tr("Maschine"), options, |group| {
                if let Value::Array(rows) = group {
                    machine(rows, true);
                }
            });
    });
}

pub(super) fn machine_name(row: &Value) -> String {
    let name = forms::text(row, "machine");
    let host = forms::text(row, "host");
    if host.is_empty() {
        return name.into();
    }
    format!("{name} ({host})")
}

fn machine(mut rows: Vec<Value>, back: bool) {
    let Some(first) = rows.first() else { return };
    let heading = machine_name(first);
    load(
        "workspaceSizes",
        json!({"member":first["member"]}),
        move |data| {
            let sizes = &data["workspaceSizes"];
            let measure = |row: &Value| sizes[forms::text(row, "id")].as_u64();
            rows.sort_by_key(|row| std::cmp::Reverse(measure(row)));
            let mut form = Form::new(&heading, tr("Schließen"), "", json!({}));
            let list = forms::append(&form.controls, "div", "");
            list.set_class_name("settings-overview");
            for row in rows {
                let size = measure(&row)
                    .map(display_bytes)
                    .unwrap_or_else(|| tr("Größe nicht verfügbar").into());
                let detail = if row["retired"] == true {
                    format!("{size}, {}", tr("Löschung ausstehend"))
                } else {
                    size
                };
                let name = forms::text(&row, "name").to_owned();
                let entry = forms::append(&list, "div", "");
                entry.set_class_name("settings-row");
                let button = Form::button(&entry, &name, move || {
                    forms::close();
                    details(row.clone());
                });
                forms::append(&button, "small", &detail);
            }
            if back {
                form = form.secondary(tr("Maschinen anzeigen"), open);
            } else {
                form = form.settings_page();
            }
            form.save();
        },
    );
}

fn display_bytes(bytes: u64) -> String {
    let mut size = bytes as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB"] {
        if size < 1024. || unit == "TiB" {
            return format!("{size:.1} {unit}");
        }
        size /= 1024.;
    }
    unreachable!()
}

pub(super) fn details(row: Value) {
    load("workspaceUsage", json!({"id":row["id"]}), move |data| {
        let usage = &data["workspaceUsage"];
        let name = forms::text(&row, "name");
        let mut form =
            Form::new(name, tr("Schließen"), "", json!({})).note(forms::text(&row, "host"));
        if usage["exists"] == true {
            let size = usage["bytes"].as_u64().unwrap_or_default();
            let label = display_bytes(size);
            form = form.note(&label).secondary(tr("Arbeitsverzeichnis leeren"), move || {
                Form::new(
                    tr("Arbeitsverzeichnis leeren"),
                    tr("Löschen"),
                    "clearWorkspace",
                    json!({"id":row["id"]}),
                )
                .note(tr("Alle Arbeitsdateien dieser Unterhaltung auf der ausgewählten Maschine werden gelöscht. Der Chat bleibt erhalten."))
                .show(|_| {if forms::return_to_list(){open()}});
            });
        } else {
            form = form.note(tr("Das Arbeitsverzeichnis ist leer."));
        }
        form.save();
    });
}
