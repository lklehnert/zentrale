use super::*;
mod pane;
use crate::document::Widget;
use web_sys::{File, Url};

const ERROR: &str = "Die Vorschau ist nicht verfügbar. Du kannst die Datei herunterladen.";

enum Source {
    Delivered(String),
    Draft(File, bool),
    Private(String),
}

impl Source {
    fn show(self, name: &str, kind: Preview) {
        let panel = Form::new(name, tr("Schließen"), "", json!({}));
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
            release_on_close(self.mount(panel.preview("div"), name, kind));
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
        Widget::Link(href, children) => {
            let link = forms::append(target, "a", "");
            link.append_child(&children).unwrap();
            if let Ok(url) = Url::new(href)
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

impl Workspace {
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
