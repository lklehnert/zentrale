use super::*;
mod pane;
use crate::document::{Document, Widget};
use wasm_bindgen_futures::spawn_local;
use web_sys::{File, Url, UrlSearchParams};

const ERROR: &str = "Die Vorschau ist nicht verfügbar. Du kannst die Datei herunterladen.";

enum Source {
    Delivered(String),
    Draft(File, bool),
    Private(String),
}

impl Source {
    fn show(self, name: &str, kind: Preview) {
        self.present(
            name,
            kind,
            Form::new(name, tr("Schließen"), "", json!({})),
            Document::default(),
        )
    }

    fn present(self, name: &str, kind: Preview, panel: Form, document: Document) {
        if let Preview::Office(editor) = kind {
            let source = match self {
                Self::Delivered(path) => path.into(),
                Self::Draft(file, false) => file.into(),
                Self::Private(_) | Self::Draft(_, true) => return,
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
        } else {
            release_on_close(self.mount(panel.preview("div"), name, kind, document));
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
        Widget::Code(language, body) => {
            let code = forms::append(target, "pre", &body);
            if !language.is_empty() {
                let _ = code.set_attribute("data-language", language);
            }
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
    Source::workspace(url, kind).present(name, kind, panel, document);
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
pub(super) fn yaml_editor(source: web_sys::Element) {
    let host = forms::append(&forms::element("controls"), "div", "");
    host.set_class_name("code-editor");
    host.set_attribute("hidden", "").unwrap();
    spawn_local(async move {
        let result = code(
            &host,
            &source,
            "YAML",
            crate::appearance::current().locale(),
        )
        .await;
        if !source.is_connected() {
            return;
        }
        if result.is_err() {
            host.remove();
            forms::element("feedback").set_text_content(Some(tr("Der Code-Editor konnte nicht geladen werden. Du kannst YAML weiterhin als Text bearbeiten."))) ;
            return;
        }
        let plain = source.parent_element().unwrap();
        let _ = plain.set_attribute("hidden", "");
        let _ = host.remove_attribute("hidden");
    })
}
