//! Render unified patches as inert text, with optional line feedback.
//! The existing highlighter is optional and cannot change the reviewed text.
use super::*;
use zentrale_transcript::patch::Coordinates;

#[wasm_bindgen(inline_js = r#"
export async function colors(lines,path){
  return (await import('/diff-syntax.js')).highlight(lines,path);
}
export function nextRows(button){
  const observer=new IntersectionObserver(entries=>{
    if(!button.isConnected||entries.some(e=>e.isIntersecting)){
      observer.disconnect();
      if(button.isConnected)button.click();
    }
  },{rootMargin:'100px'});
  button.addEventListener('click',()=>observer.disconnect(),{once:true});
  observer.observe(button);
}
"#)]
extern "C" {
    #[wasm_bindgen(catch)]
    async fn colors(lines: String, path: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_name=nextRows)]
    fn observe(button: &HtmlButtonElement);
}

#[wasm_bindgen]
pub fn render_diff(host: Element, data: &str) -> Result<(), JsValue> {
    let change = serde_json::from_str(data).map_err(|_| "Invalid file change")?;
    show(&host, &change, None);
    Ok(())
}

pub type Comment = Rc<dyn Fn(&Value)>;
struct Patch {
    lines: Vec<Value>,
    highlighted: RefCell<Value>,
    comment: Option<Comment>,
}

fn color(code: &Element, tokens: &Value) {
    let Some(tokens) = tokens.as_array() else {
        return;
    };
    let joined: String = tokens.iter().map(|t| text(t, "text")).collect();
    if code.text_content().as_deref() != Some(&joined) {
        return;
    }
    code.set_text_content(None);
    for token in tokens {
        append(code, "span", text(token, "text")).set_class_name(text(token, "className"));
    }
}

impl Patch {
    fn page(self: &Rc<Self>, body: &Element, start: usize) {
        for (i, line) in self.lines.iter().enumerate().skip(start).take(80) {
            let row = append(body, "tr", "");
            row.set_class_name(text(line, "kind"));
            for (key, label) in [
                ("oldLine", tr("Alte Zeile", "Old line")),
                ("newLine", tr("Neue Zeile", "New line")),
            ] {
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
            let code = append(
                &append(&row, "td", ""),
                "code",
                if text(line, "kind") == "note" && value == "\\ No newline at end of file" {
                    tr(
                        "Kein Zeilenumbruch am Dateiende",
                        "No newline at end of file",
                    )
                } else {
                    value
                },
            );
            code.set_class_name("syntax-highlight");
            color(&code, &self.highlighted.borrow()[i]);
        }
        let next = start + 80;
        if next < self.lines.len() {
            let button: HtmlButtonElement = append(
                &body.parent_element().unwrap().parent_element().unwrap(),
                "button",
                tr("Weitere Zeilen", "More lines"),
            )
            .unchecked_into();
            button.set_type("button");
            let patch = self.clone();
            let body = body.clone();
            let click = Closure::once_into_js(move |evt: web_sys::Event| {
                evt.current_target()
                    .unwrap()
                    .unchecked_into::<Element>()
                    .remove();
                patch.page(&body, next)
            });
            button.set_onclick(Some(click.unchecked_ref()));
            observe(&button);
        }
    }
}

pub fn show(host: &Element, change: &Value, comment: Option<Comment>) {
    let raw = text(change, "patch");
    let path = text(change, "path");
    let mut cursor = Coordinates::default();
    let lines = raw
        .split_terminator('\n')
        .filter_map(|s| {
            let line = cursor.parse(s);
            (line.kind != "metadata").then(
                || json!({"kind":line.kind,"text":line.text,"oldLine":line.old,"newLine":line.new}),
            )
        })
        .collect::<Vec<_>>();
    let note = match text(change, "notice") {
        "binary" => tr(
            "Für Binärdateien ist kein Text-Diff verfügbar.",
            "No text diff is available for binary files.",
        ),
        "too_large" => tr(
            "Die Datei ist für einen Text-Diff zu groß.",
            "File too large for a text diff.",
        ),
        "unavailable" => tr(
            "Der vorherige Dateiinhalt konnte nicht gelesen werden.",
            "Previous file contents unavailable.",
        ),
        "worktree_truncated" => tr(
            "Der Git-Diff wird gekürzt angezeigt.",
            "The Git diff is truncated.",
        ),
        "directory" => tr(
            "Verzeichnis entfernt. Für Verzeichnisse ist kein Text-Diff verfügbar.",
            "Directory removed. No text diff is available for directories.",
        ),
        "" if change["truncated"] == true => tr(
            "Diff gekürzt. Die Zeilenzähler gelten für die gesamte Änderung.",
            "Diff truncated. Line counts cover the entire change.",
        ),
        "" if raw.trim().is_empty() => {
            if change["kind"] == "unchanged" {
                tr("Dateiinhalt unverändert.", "File contents unchanged.")
            } else {
                tr("Leere Datei.", "Empty file.")
            }
        }
        "" => "",
        _ => tr("Kein Text-Diff verfügbar.", "No text diff available."),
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
    let name = format!("{}: {path}", tr("Dateiänderungen", "File changes"));
    area.set_attribute("aria-label", &name).unwrap();
    let table = append(&area, "table", "");
    append(&table, "caption", &name);
    let header = append(&append(&table, "thead", ""), "tr", "");
    for name in [
        tr("Alte Zeile", "Old line"),
        tr("Neue Zeile", "New line"),
        tr("Änderung", "Change"),
        tr("Inhalt", "Content"),
    ] {
        append(&header, "th", name);
    }
    let body = append(&table, "tbody", "");
    let patch = Rc::new(Patch {
        lines,
        highlighted: RefCell::default(),
        comment,
    });
    patch.page(&body, 0);
    let path = path.to_string();
    spawn_local(async move {
        let lines = serde_json::to_string(&patch.lines).unwrap();
        if let Ok(result) = colors(lines, &path).await
            && body.is_connected()
            && let Some(data) = result
                .as_string()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        {
            let nodes = body.query_selector_all("code").unwrap();
            for index in 0..nodes.length() {
                color(
                    &nodes.get(index).unwrap().unchecked_into(),
                    &data[index as usize],
                );
            }
            patch.highlighted.replace(data);
        }
    });
}
