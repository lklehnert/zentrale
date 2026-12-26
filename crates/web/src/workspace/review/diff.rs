//! Render unified patches as inert text, with optional line feedback.
use super::*;
use zentrale_transcript::patch::Coordinates;

pub type Comment = Rc<dyn Fn(&Value)>;
struct Patch {
    lines: Vec<Value>,
    comment: Option<Comment>,
}

impl Patch {
    fn page(self: &Rc<Self>, body: &Element, start: usize) {
        for line in self.lines.iter().skip(start).take(80) {
            let row = append(body, "tr", "");
            row.set_class_name(text(line, "kind"));
            for (key, label) in [("oldLine", tr("Alte Zeile")), ("newLine", tr("Neue Zeile"))] {
                let cell = append(&row, "td", "");
                let Some(n) = line[key].as_u64() else {
                    continue;
                };
                if let Some(comment) = self
                    .comment
                    .as_ref()
                    .filter(|_| key == "newLine" || line["newLine"].is_null())
                {
                    let line = line.clone();
                    let select = comment.clone();
                    let b = Form::button(&cell, &n.to_string(), move || select(&line));
                    b.set_attribute("aria-label", &format!("{label} {n}"))
                        .unwrap();
                } else {
                    cell.set_text_content(Some(&n.to_string()));
                }
            }
            append(
                &row,
                "td",
                match text(line, "kind") {
                    "added" => "+",
                    "removed" => "−",
                    _ => "",
                },
            );
            let value = text(line, "text");
            append(
                &append(&row, "td", ""),
                "code",
                if text(line, "kind") == "note" && value == "\\ No newline at end of file" {
                    tr("Kein Zeilenumbruch am Dateiende")
                } else {
                    value
                },
            );
        }
        let next = start + 80;
        if next < self.lines.len() {
            let patch = self.clone();
            forms::more_rows(body, move |body| patch.page(body, next));
        }
    }
}

pub fn show(host: &Element, change: &Value, comment: Option<Comment>) {
    let raw = text(change, "patch");
    let path = change["path"]
        .as_str()
        .unwrap_or_else(|| text(change, "url"));
    let mut cursor = Coordinates::default();
    let lines = raw
        .split_terminator('\n')
        .filter_map(|s| {
            let line = cursor.parse(s);
            // A proposal can span multiple paths and include mode-only changes.
            (line.kind != "metadata" || s.starts_with("diff --git ") || s.contains(" mode ")).then(
                || json!({"kind":line.kind,"text":line.text,"oldLine":line.old,"newLine":line.new}),
            )
        })
        .collect::<Vec<_>>();
    let note = match text(change, "notice") {
        "binary" => tr("Für Binärdateien ist kein Text-Diff verfügbar."),
        "too_large" => tr("Die Datei ist für einen Text-Diff zu groß."),
        "unavailable" => tr("Der vorherige Dateiinhalt konnte nicht gelesen werden."),
        "worktree_truncated" => tr("Der Git-Diff wird gekürzt angezeigt."),
        "directory" => tr("Verzeichnis entfernt. Für Verzeichnisse ist kein Text-Diff verfügbar."),
        "" if change["truncated"] == true => {
            tr("Diff gekürzt. Die Zeilenzähler gelten für die gesamte Änderung.")
        }
        "" if raw.trim().is_empty() => {
            if change["kind"] == "unchanged" {
                tr("Dateiinhalt unverändert.")
            } else {
                tr("Leere Datei.")
            }
        }
        "" => "",
        _ => crate::appearance::variant("Kein Text-Diff verfügbar.", "No text diff available."),
    };
    if !note.is_empty() {
        append(host, "p", note)
            .set_attribute("role", "note")
            .unwrap();
    }
    if lines.is_empty() {
        if !raw.trim().is_empty() {
            append(host, "pre", raw).set_class_name("patch");
        }
        return;
    }
    let area = append(host, "div", "");
    area.set_class_name("file-diff");
    area.set_attribute("role", "region").unwrap();
    area.set_attribute("tabindex", "0").unwrap();
    let name = format!("{}: {path}", tr("Dateiänderungen"));
    area.set_attribute("aria-label", &name).unwrap();
    let table = append(&area, "table", "");
    append(&table, "caption", &name);
    let header = append(&append(&table, "thead", ""), "tr", "");
    for name in [
        tr("Alte Zeile"),
        tr("Neue Zeile"),
        tr("Änderung"),
        tr("Inhalt"),
    ] {
        append(&header, "th", name);
    }
    let body = append(&table, "tbody", "");
    Rc::new(Patch { lines, comment }).page(&body, 0);
}
