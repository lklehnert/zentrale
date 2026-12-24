use super::*;
use crate::browser::window;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{RequestInit, RequestRedirect, Response, UrlSearchParams, js_sys::Uint8Array};

// Decode at most 192 KiB, even when the file is a large log.
const LIMIT: usize = 192 * 1024;
const ERROR: &str = "Die Vorschau ist nicht verfügbar. Du kannst die Datei herunterladen.";

fn text(bytes: &[u8], truncated: bool) -> String {
    let mut content = String::from_utf8_lossy(bytes).into_owned();
    if truncated {
        content.push_str("\n\n… Vorschau gekürzt");
    }
    content
}

fn private_text(data: &str) -> Option<String> {
    let slice = data.get(..data.len().min(LIMIT / 3 * 4))?;
    let raw = window().atob(slice).ok()?;
    let bytes = raw.chars().map(|c| c as u8).collect::<Vec<_>>();
    Some(text(&bytes, data.len() > slice.len()))
}

async fn read_text(path: &str) -> Option<String> {
    let options = RequestInit::new();
    options.set_redirect(RequestRedirect::Error);
    let response: Response = JsFuture::from(window().fetch_with_str_and_init(path, &options))
        .await
        .ok()?
        .dyn_into()
        .ok()?;
    if !response.ok() {
        return None;
    }
    let bytes = Uint8Array::new(&JsFuture::from(response.array_buffer().ok()?).await.ok()?);
    Some(text(
        &bytes.subarray(0, LIMIT as u32).to_vec(),
        bytes.length() as usize > LIMIT,
    ))
}

impl Workspace {
    pub(super) fn preview_file(&self, owner: &str, id: &str, name: &str, kind: Preview) {
        let data = match &self.private {
            Some(chat) if chat.owner == owner => {
                let Some(data) = chat.session.files.get(id) else {
                    return;
                };
                Some(data)
            }
            None if valid_id(owner) && valid_id(id) => None,
            _ => return,
        };
        let panel = Form::new(name, "Schließen", "", json!({}));
        let path = format!("/attachments/{owner}/{id}");
        match kind {
            Preview::Image(mime) => {
                let image = panel.preview("img");
                let src = match data {
                    Some(encoded) => format!("data:{mime};base64,{encoded}"),
                    None => path,
                };
                let _ = image.set_attribute("alt", name);
                let _ = image.set_attribute("src", &src);
            }
            Preview::Text => {
                let output = panel.preview("pre");
                if let Some(data) = data {
                    output.set_text_content(Some(private_text(data).as_deref().unwrap_or(ERROR)));
                } else {
                    output.set_text_content(Some("Wird geladen …"));
                    spawn_local(async move {
                        let value = read_text(&format!("{path}?download=1")).await;
                        if output.is_connected() {
                            output.set_text_content(Some(value.as_deref().unwrap_or(ERROR)));
                        }
                    });
                }
            }
            Preview::Pdf if data.is_none() => {
                let params = UrlSearchParams::new().unwrap();
                params.set("file", &format!("{path}?download=1"));
                let frame = panel.preview("iframe");
                let _ = frame.set_attribute("title", name);
                let _ = frame.set_attribute(
                    "src",
                    &format!("/pdfjs/web/viewer.html?{}", params.to_string()),
                );
            }
            Preview::Office(editor) if data.is_none() => {
                let frame = panel
                    .preview("iframe")
                    .unchecked_into::<web_sys::HtmlIFrameElement>();
                let info = forms::append(
                    &frame.parent_element().unwrap(),
                    "output",
                    "Office-Vorschau wird gestartet …",
                );
                frame.set_title(&format!("Euro-Office · {name}"));
                let _ = frame.style().set_property("visibility", "hidden");
                let show = frame.clone();
                let result = crate::office::OfficeViewer::attach(
                    frame,
                    editor.into(),
                    "de-DE".into(),
                    move |event| {
                        if !show.is_connected() {
                            return;
                        }
                        match event {
                            "dismiss" => forms::close(),
                            "ready" => {
                                let _ = show.style().remove_property("visibility");
                                info.remove();
                            }
                            "error" => {
                                info.set_text_content(Some(ERROR));
                                show.remove();
                            }
                            _ => info.set_text_content(Some("Datei wird geladen …")),
                        }
                    },
                );
                if let Ok(viewer) = result {
                    viewer.open(name.into(), format!("{path}?download=1").into());
                    let release = Closure::once_into_js(move || {
                        forms::panel().set_onclose(None);
                        drop(viewer);
                    });
                    forms::panel().set_onclose(Some(release.unchecked_ref()));
                } else {
                    forms::close();
                }
            }
            Preview::Pdf | Preview::Office(_) => {}
        }
    }
}
