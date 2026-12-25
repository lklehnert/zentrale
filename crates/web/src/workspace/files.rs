use super::*;
use crate::browser::window;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    File, RequestInit, RequestRedirect, Response, Url, UrlSearchParams, js_sys::Uint8Array,
};

// Decode at most 192 KiB, even when the file is a large log.
const LIMIT: usize = 192 * 1024;
const ERROR: &str = "Die Vorschau ist nicht verfügbar. Du kannst die Datei herunterladen.";

fn text(bytes: &[u8], truncated: bool) -> String {
    let mut content = String::from_utf8_lossy(bytes).into_owned();
    if truncated {
        content.push_str("\n\n");
        content.push_str(tr("… Vorschau gekürzt"));
    }
    content
}

enum Source {
    Delivered(String),
    Draft(File),
    Private(String),
}

struct LocalUrl(String);

impl Drop for LocalUrl {
    fn drop(&mut self) {
        let _ = Url::revoke_object_url(&self.0);
    }
}

impl Source {
    fn url(&self, kind: Preview) -> Option<String> {
        match self {
            Self::Delivered(path) => Some(path.clone()),
            Self::Draft(file) => {
                let url = Url::create_object_url_with_blob(file).ok()?;
                release_on_close(LocalUrl(url.clone()));
                Some(url)
            }
            Self::Private(data) => match kind {
                Preview::Image(mime) => Some(format!("data:{mime};base64,{data}")),
                _ => None,
            },
        }
    }

    async fn read(self, limit: usize) -> Option<(Vec<u8>, bool)> {
        let promise = match self {
            Self::Private(data) => {
                let slice = data.get(..data.len().min(limit.div_ceil(3) * 4))?;
                let raw = window().atob(slice).ok()?;
                let mut bytes = raw
                    .chars()
                    .map(|c| c as u8)
                    .take(limit + 1)
                    .collect::<Vec<_>>();
                let truncated = data.len() > slice.len() || bytes.len() > limit;
                bytes.truncate(limit);
                return Some((bytes, truncated));
            }
            Self::Draft(file) => file
                .slice_with_f64_and_f64(0., (limit + 1) as f64)
                .ok()?
                .array_buffer(),
            Self::Delivered(path) => {
                let options = RequestInit::new();
                options.set_redirect(RequestRedirect::Error);
                let response: Response =
                    JsFuture::from(window().fetch_with_str_and_init(&path, &options))
                        .await
                        .ok()?
                        .dyn_into()
                        .ok()?;
                if !response.ok() {
                    return None;
                }
                response.array_buffer().ok()?
            }
        };
        let bytes = Uint8Array::new(&JsFuture::from(promise).await.ok()?);
        Some((
            bytes.subarray(0, limit as u32).to_vec(),
            bytes.length() as usize > limit,
        ))
    }

    fn show(self, name: &str, kind: Preview) {
        self.present(
            name,
            kind,
            Form::new(name, tr("Schließen"), "", json!({})),
            None,
        )
    }

    fn present(self, name: &str, kind: Preview, panel: Form, line: Option<u32>) {
        match kind {
            Preview::Image(_) | Preview::Pdf => {
                let Some(url) = self.url(kind) else { return };
                if kind == Preview::Pdf {
                    let params = UrlSearchParams::new().unwrap();
                    params.set("file", &url);
                    let frame = panel.preview("iframe");
                    let _ = frame.set_attribute("title", name);
                    let _ = frame.set_attribute(
                        "src",
                        &format!("/pdfjs/web/viewer.html?{}", params.to_string()),
                    );
                } else {
                    let image = panel.preview("img");
                    let _ = image.set_attribute("alt", name);
                    let _ = image.set_attribute("src", &url);
                }
            }
            Preview::Text | Preview::Gaeb => {
                let output = if kind == Preview::Text {
                    panel.preview("pre")
                } else {
                    let host = panel.preview("div");
                    host.set_class_name("preview activity");
                    host
                };
                output.set_text_content(Some(tr("Wird geladen …")));
                let name = name.to_owned();
                let code = matches!(self, Self::Delivered(_));
                spawn_local(async move {
                    let data = self
                        .read(if kind == Preview::Text {
                            LIMIT
                        } else {
                            20 * 1024 * 1024
                        })
                        .await;
                    if !output.is_connected() {
                        return;
                    }
                    if let Some((bytes, truncated)) = data {
                        if kind == Preview::Text {
                            output.set_text_content(Some(&text(&bytes, truncated)));
                            if code
                                && !truncated
                                && (line.is_some() || !name.to_ascii_lowercase().ends_with(".txt"))
                            {
                                if let Some(line) = line {
                                    let _ = output.set_attribute("data-line", &line.to_string());
                                }
                                code_editor(output, &name, false)
                            }
                            return;
                        }
                        if !truncated
                            && let Ok(viewer) = crate::gaeb::GaebViewer::new(
                                output.clone(),
                                &name,
                                &bytes,
                                true,
                                None,
                            )
                        {
                            release_on_close(viewer);
                            return;
                        }
                    }
                    output.set_text_content(Some(tr(ERROR)));
                });
            }
            Preview::Office(editor) => {
                let source = match self {
                    Self::Delivered(path) => path.into(),
                    Self::Draft(file) => file.into(),
                    Self::Private(_) => return,
                };
                let frame = panel
                    .preview("iframe")
                    .unchecked_into::<web_sys::HtmlIFrameElement>();
                let info = forms::append(
                    &frame.parent_element().unwrap(),
                    "output",
                    tr("Office-Vorschau wird gestartet …"),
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
                                info.set_text_content(Some(tr(ERROR)));
                                show.remove();
                            }
                            _ => info.set_text_content(Some(tr("Datei wird geladen …"))),
                        }
                    },
                );
                if let Ok(viewer) = result {
                    viewer.open(name.into(), source);
                    release_on_close(viewer);
                } else {
                    forms::close();
                }
            }
        }
    }
}

fn release_on_close(viewer: impl 'static + Sized) {
    let release = Closure::once_into_js(move || {
        forms::panel().set_onclose(None);
        drop(viewer);
    });
    forms::panel().set_onclose(Some(release.unchecked_ref()));
}

pub(super) fn open_workspace(target: &str) {
    let (url, line) = target
        .split_once("#L")
        .map_or((target, None), |(url, n)| (url, n.parse().ok()));
    let Some(path) = url
        .split_once('?')
        .and_then(|(_, query)| UrlSearchParams::new_with_str(query).ok()?.get("path"))
    else {
        return;
    };
    let name = path.rsplit('/').next().unwrap_or(&path);
    let panel = Form::new(name, tr("Schließen"), "", json!({})).link(tr("Herunterladen"), url);
    let Some(kind) = Preview::workspace(name) else {
        return panel.save();
    };
    let preview = match kind {
        Preview::Pdf => "pdf",
        Preview::Text => "text",
        Preview::Image(_) => "image",
        Preview::Office(_) => "office",
        Preview::Gaeb => "gaeb",
    };
    Source::Delivered(format!("{url}&preview={preview}")).present(name, kind, panel, line);
}

impl Workspace {
    pub(super) fn workspace_file(&mut self) {
        let Some(a) = self
            .chat
            .agent
            .as_ref()
            .filter(|_| self.can_write() && self.private.is_none())
        else {
            return;
        };
        Form::new(
            tr("Datei öffnen"),
            tr("Öffnen"),
            "",
            json!({"group":a.project_id,"agent":a.id}),
        )
        .field("path", tr("Pfad im Arbeitsverzeichnis"), "text", "")
        .prepare(|v| {
            let url = crate::workspace_link::manual(
                v["group"].as_str().unwrap_or_default(),
                v["agent"].as_str().unwrap_or_default(),
                v["path"].as_str().unwrap_or_default(),
            )
            .ok_or(tr(
                "Gib einen Pfad im Arbeitsverzeichnis dieser Unterhaltung ein.",
            ))?;
            v["url"] = url.into();
            Ok(())
        })
        .show(|v| {
            if let Some(url) = v["url"].as_str() {
                open_workspace(url)
            }
        })
    }

    pub(super) fn preview_file(&self, owner: &str, id: &str, name: &str, kind: Preview) {
        let source = match &self.private {
            Some(chat) if chat.owner == owner => {
                let Some(data) = chat.session.files.get(id) else {
                    return;
                };
                Source::Private(data.clone())
            }
            None if valid_id(owner) && valid_id(id) => {
                let query = if matches!(kind, Preview::Image(_)) {
                    ""
                } else {
                    "?download=1"
                };
                Source::Delivered(format!("/attachments/{owner}/{id}{query}"))
            }
            _ => return,
        };
        source.show(name, kind);
    }
    pub(super) fn draft_preview(
        &self,
        upload: &Upload,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let file = upload.file.clone();
        let kind = Attachment::kind(&file.name(), &file.type_(), self.private.is_some())?;
        let owner = self.private.as_ref().map(|chat| chat.owner.clone());
        Some(button(tr("Ansehen"), false, cx, move |w| {
            if w.private.as_ref().map(|chat| &chat.owner) == owner.as_ref() {
                Source::Draft(file.clone()).show(&file.name(), kind)
            }
        }))
    }
}

#[wasm_bindgen(inline_js = r#"
export async function code(host,source,name,locale){
  await (await import("/code-editor.js")).panelEditor(host,source,name,locale);
}
"#)]
extern "C" {
    #[wasm_bindgen(catch)]
    async fn code(
        host: &web_sys::Element,
        source: &web_sys::Element,
        name: &str,
        locale: &str,
    ) -> Result<JsValue, JsValue>;
}

// The plain text remains available throughout loading and on failure.
pub(super) fn code_editor(source: web_sys::Element, name: &str, editable: bool) {
    let host = forms::append(&forms::element("controls"), "div", "");
    host.set_class_name("code-editor");
    host.set_attribute("hidden", "").unwrap();
    let name = name.to_owned();
    spawn_local(async move {
        let result = code(&host, &source, &name, crate::appearance::current().locale()).await;
        if !source.is_connected() {
            return;
        }
        if result.is_err() {
            host.remove();
            if editable {
                forms::element("feedback").set_text_content(Some(tr("Der Code-Editor konnte nicht geladen werden. Du kannst YAML weiterhin als Text bearbeiten.")))
            }
            return;
        }
        let plain = if editable {
            source.parent_element().unwrap()
        } else {
            source
        };
        let _ = plain.set_attribute("hidden", "");
        let _ = host.remove_attribute("hidden");
    })
}
