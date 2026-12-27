//! Render transcript patches as selectable text in their activity row.
use super::*;
use forms::text;
use gpui_kit::{ClickEvent, Div, component::button::Button};
use zentrale_transcript::patch::Coordinates;

pub const PAGE: usize = 80;

pub fn title(change: &Value) -> String {
    let path = change["path"]
        .as_str()
        .unwrap_or_else(|| text(change, "url"));
    match (change["added"].as_u64(), change["removed"].as_u64()) {
        (Some(added), Some(removed)) => format!("{path}   +{added}  −{removed}"),
        _ => path.to_owned(),
    }
}

pub fn show(
    change: &Value,
    limit: usize,
    more: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let raw = text(change, "patch");
    let mut cursor = Coordinates::default();
    let mut lines = raw
        .split_terminator('\n')
        .filter_map(|s| {
            let line = cursor.parse(s);
            // Keep mode-only changes alongside normal hunks.
            (line.kind != "metadata" || s.starts_with("diff --git ") || s.contains(" mode "))
                .then_some(line)
        })
        .peekable();
    let mut body = div().flex().flex_col().min_w_0().gap_1();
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
        body = body.child(div().text_sm().text_color(color(MUTED)).child(note));
    }
    let mut code = div()
        .id("diff-lines")
        .font_family("JetBrains Mono")
        .text_xs()
        .line_height(px(19.))
        .bg(color(CODE))
        .rounded_md()
        .p_2()
        .min_w_0()
        .overflow_x_scroll()
        .whitespace_nowrap();
    if lines.peek().is_none() {
        return body.when(!raw.trim().is_empty(), |d| {
            d.child(code.child(response::SelectableRun::plain("raw-diff", raw)))
        });
    }
    for (index, line) in lines.by_ref().take(limit).enumerate() {
        let value = match line.text {
            "\\ No newline at end of file" if line.kind == "note" => {
                tr("Kein Zeilenumbruch am Dateiende")
            }
            value => value,
        };
        let (mark, tone) = match line.kind {
            "added" => ("+", (0x197045, 0x8cdfae)),
            "removed" => ("−", (0xad402b, 0xffac99)),
            "context" => (" ", INK),
            _ => (" ", MUTED),
        };
        let numbers = |value: Option<u64>| {
            div()
                .w(px(52.))
                .pr_2()
                .flex_none()
                .text_right()
                .text_color(color(MUTED))
                .child(value.map_or_else(String::new, |number| number.to_string()))
        };
        code = code.child(
            div()
                .id(index)
                .flex()
                .child(numbers(line.old))
                .child(numbers(line.new))
                .child(
                    div()
                        .w(px(18.))
                        .flex_none()
                        .child(mark)
                        .text_color(color(tone)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(color(tone))
                        .child(response::SelectableRun::plain("patch-text", value)),
                ),
        );
    }
    body.child(code).when(lines.peek().is_some(), |body| {
        body.child(
            div().flex().child(
                Button::new("more-diff")
                    .ghost()
                    .small()
                    .label(tr("Weitere Zeilen"))
                    .on_click(more),
            ),
        )
    })
}
