use super::*;
use crate::browser::window;
use crate::document::{Document, Widget};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    File, RequestInit, RequestRedirect, Response, Url, UrlSearchParams, js_sys::Uint8Array,
};
use zentrale_engine::attachments::workspace_limit;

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
    Draft(File, bool),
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
            Self::Draft(file, _) => {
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
            Self::Draft(file, _) => file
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
            Document::default(),
        )
    }

    fn present(self, name: &str, kind: Preview, panel: Form, document: Document) {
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
                let private = matches!(self, Self::Private(_) | Self::Draft(_, true));
                let filename = name.to_ascii_lowercase();
                let markdown = !private
                    && filename
                        .rsplit_once('.')
                        .is_some_and(|(_, ext)| matches!(ext, "md" | "markdown" | "mdown"));
                let output = panel.preview(if kind == Preview::Gaeb || markdown {
                    "div"
                } else {
                    "pre"
                });
                output.set_text_content(Some(tr("Wird geladen …")));
                let limit = match kind {
                    Preview::Gaeb => workspace_limit("gaeb") as usize,
                    _ if markdown => workspace_limit("text") as usize,
                    _ => LIMIT,
                };
                let name = name.to_owned();
                spawn_local(async move {
                    let data = self.read(limit).await;
                    if !output.is_connected() {
                        return;
                    }
                    let Some((bytes, truncated)) = data else {
                        return output.set_text_content(Some(tr(ERROR)));
                    };
                    if kind == Preview::Gaeb {
                        output.set_class_name("preview activity");
                        if !truncated
                            && let Ok(viewer) = crate::gaeb::GaebViewer::new(
                                output.clone(),
                                &name,
                                &bytes,
                                !crate::appearance::current().english,
                                None,
                            )
                        {
                            release_on_close(viewer);
                        } else {
                            output.set_text_content(Some(tr(ERROR)))
                        }
                        return;
                    }
                    let source = text(&bytes, truncated);
                    if markdown && !truncated {
                        document.render(&output, &source, document_control);
                    } else {
                        output.set_text_content(Some(&source));
                        if !private && !truncated && !filename.ends_with(".txt") {
                            if let Some(line) = document.line {
                                let _ = output.set_attribute("data-line", &line.to_string());
                            }
                            code_editor(output, &name, false);
                            return;
                        }
                        if let Some(line) = document.line {
                            crate::document::plain_text(&output, &source, line);
                        }
                    }
                    if let Ok(Some(mark)) = output.query_selector("[data-line]") {
                        mark.scroll_into_view();
                    }
                });
            }
            Preview::Office(editor) => {
                let source = match self {
                    Self::Delivered(path) => path.into(),
                    Self::Draft(file, _) => file.into(),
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
                    if crate::appearance::current().english {
                        "en-US"
                    } else {
                        "de-DE"
                    }
                    .into(),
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

// Do not consume a parent's close handler or a late close event from
// the path picker that opened this viewer.
fn release_on_close(viewer: impl 'static + Sized) {
    let outer = forms::panel().onclose();
    let resource = std::cell::Cell::new(Some(viewer));
    let release = Closure::<dyn Fn()>::new(move || {
        let panel = forms::panel();
        if panel.open() {
            return;
        }
        resource.take();
        panel.set_onclose(outer.as_ref());
        if let Some(restore) = &outer {
            let _ = restore.call0(&JsValue::NULL);
        }
    });
    forms::panel().set_onclose(Some(release.into_js_value().unchecked_ref()));
}

fn document_control(target: &web_sys::Element, widget: Widget) {
    match widget {
        Widget::Code(_, body) => {
            forms::append(target, "pre", &body);
        }
        Widget::Math(expression) => target.set_text_content(Some(expression)),
        Widget::Link(href, location, children) => {
            let link = forms::append(target, "a", "");
            link.append_child(&children).unwrap();
            if let Some((_, mut url, line)) = location {
                if let Some(n) = line {
                    url.push_str(&format!("#L{n}"))
                }
                link.set_attribute("href", &url).unwrap();
                let click = Closure::<dyn Fn(web_sys::Event)>::new(move |event: web_sys::Event| {
                    event.prevent_default();
                    forms::child(|| open_workspace(&url), |_| {});
                });
                link.unchecked_into::<web_sys::HtmlElement>()
                    .set_onclick(Some(click.into_js_value().unchecked_ref()));
            } else if let Ok(url) = Url::new(href)
                && matches!(url.protocol().as_str(), "https:" | "http:")
                && url.username().is_empty()
                && url.password().is_empty()
            {
                link.set_attribute("href", &url.href()).unwrap();
                link.set_attribute("target", "_blank").unwrap();
                link.set_attribute("rel", "noopener noreferrer").unwrap();
            }
        }
    }
}

pub(super) fn open_workspace(target: &str) {
    let (url, line) = target
        .split_once("#L")
        .map_or((target, None), |(url, n)| (url, n.parse().ok()));
    let Some((route, query)) = url
        .strip_prefix("/workspace-file/")
        .and_then(|route| route.split_once('?'))
    else {
        return;
    };
    let Ok(query) = UrlSearchParams::new_with_str(query) else {
        return;
    };
    let Some(path) = query.get("path") else {
        return;
    };
    let (group, agent) = if let Some(id) = route.strip_prefix("chat/") {
        (String::new(), id.to_owned())
    } else {
        (route.to_owned(), query.get("agent").unwrap_or_default())
    };
    let document = Document {
        group,
        agent,
        document: path.clone(),
        line,
        ..Document::default()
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
    Source::Delivered(format!("{url}&preview={preview}")).present(name, kind, panel, document);
}

impl Workspace {
    pub(super) fn workspace_file(&mut self) {
        let Some(a) = self
            .chat
            .agent
            .as_ref()
            .filter(|_| self.chat.can_write() && self.private.is_none())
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
                Source::Draft(file.clone(), owner.is_some()).show(&file.name(), kind)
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
