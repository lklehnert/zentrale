//! Read-only document previews in the application's GPUI dialog layer.
use super::{
    Source,
    pane::{LARGE, PRIVATE_LIMIT},
};
use crate::{
    appearance::{CODE, MUTED, label as tr},
    gaeb::{Bill, GaebViewer},
    preview::{Preview, gaeb_root},
    workspace::{
        color, dialogs,
        response::{SelectableRun, file_prose},
    },
};
use gpui_kit::{
    Context, Entity, ScrollHandle, Window,
    component::{WindowExt as _, dialog::DialogEntrance, scroll::ScrollableElement as _},
    div,
    prelude::*,
    px,
};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::{AbortController, AbortSignal, HtmlElement};
use zentrale_engine::attachments::workspace_limit;
use zentrale_transcript::markdown::{Block, parse};

const INVALID: &str = "Diese GAEB-Datei ist ungültig oder wird nicht unterstützt.";

pub(super) fn open(source: Source, name: &str, kind: Preview) {
    let name = name.to_owned();
    let scope = crate::forms::generation();
    dialogs::in_window(move |window, cx| {
        if scope != crate::forms::generation()
            || crate::forms::is_open()
            || window.has_active_dialog(cx)
        {
            return;
        }
        let doc = crate::browser::window().document().unwrap();
        let focus = doc
            .active_element()
            .and_then(|el| el.dyn_into::<HtmlElement>().ok());
        let abort = AbortController::new().unwrap();
        let signal = abort.signal();
        let panel = cx.new(|_| Panel {
            content: Content::Loading,
            abort: abort.clone(),
            scroll: ScrollHandle::new(),
        });
        let weak = panel.downgrade();
        let title = name.clone();
        let announcement = doc.get_element_by_id("dialog-announcement");
        if let Some(status) = announcement {
            status.set_text_content(Some(&title));
        }
        window.open_dialog(cx, move |dialog, _, _| {
            let focus = focus.clone();
            let abort = abort.clone();
            dialog
                .centered()
                .title(title.clone())
                .width(px(if kind == Preview::Gaeb { 1060. } else { 960. }))
                .entrance(DialogEntrance::None)
                .child(panel.clone())
                .on_close(move |_, window, _| {
                    abort.abort();
                    dialogs::restore_focus(window, focus.clone());
                })
        });
        spawn_local(async move {
            let result = read(source, kind, &signal).await;
            if signal.aborted() {
                return;
            }
            dialogs::in_window(move |window, cx| {
                if signal.aborted() {
                    return;
                }
                if let Some(panel) = weak.upgrade() {
                    panel.update(cx, |panel, cx| {
                        panel.content = match result {
                            Ok(Document::Gaeb(bill)) => Content::Gaeb(
                                cx.new(|cx| GaebViewer::new(*bill, &name, window, cx)),
                            ),
                            Ok(Document::Markdown(blocks, links)) => {
                                Content::Markdown(blocks, links)
                            }
                            Ok(Document::Text(text)) => Content::Text(text),
                            Err(label) => Content::Error(label),
                        };
                        cx.notify();
                    });
                }
            });
        });
    });
}

enum Document {
    Gaeb(Box<Bill>),
    Markdown(Vec<Block>, bool),
    Text(String),
}

async fn read(
    source: Source,
    kind: Preview,
    signal: &AbortSignal,
) -> Result<Document, &'static str> {
    let private = source.private();
    let clip = private && kind == Preview::Markdown;
    let limit = if clip {
        PRIVATE_LIMIT
    } else {
        workspace_limit(kind.request()) as usize
    };
    let (bytes, truncated) = source.bytes(signal, limit, clip).await?;
    if truncated && !clip {
        return Err(LARGE);
    }
    if kind == Preview::Gaeb || kind == Preview::Text && gaeb_root(&bytes) {
        return Bill::read(&bytes)
            .map(|bill| Document::Gaeb(Box::new(bill)))
            .ok_or(INVALID);
    }
    let text = String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes));
    Ok(if kind == Preview::Markdown {
        let mut blocks = parse(&text);
        if truncated {
            blocks.push(Block {
                text: tr("… Vorschau gekürzt").into(),
                quote: true,
                ..Block::default()
            });
        }
        Document::Markdown(blocks, !private)
    } else {
        Document::Text(text.into_owned())
    })
}

enum Content {
    Loading,
    Error(&'static str),
    Gaeb(Entity<GaebViewer>),
    Markdown(Vec<Block>, bool),
    Text(String),
}

struct Panel {
    abort: AbortController,
    content: Content,
    scroll: ScrollHandle,
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let body = match &self.content {
            Content::Markdown(blocks, links) if !blocks.is_empty() => {
                file_prose(blocks, *links, &self.scroll)
            }
            _ => div(),
        };
        let body = body
            .id("document-preview")
            .min_w_0()
            .w_full()
            .pr_2()
            .py_2()
            .max_h(window.viewport_size().height * 0.79)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .vertical_scrollbar(&self.scroll);
        match &self.content {
            Content::Loading => body
                .text_color(color(MUTED))
                .child(tr("Datei wird geladen …")),
            Content::Error(label) => body.child(tr(label)),
            Content::Gaeb(view) => body.child(view.clone()),
            Content::Markdown(blocks, _) if !blocks.is_empty() => body,
            Content::Text(text) if !text.is_empty() => body.child(
                div()
                    .p_3()
                    .bg(color(CODE))
                    .rounded_md()
                    .font_family("JetBrains Mono")
                    .text_sm()
                    .child(SelectableRun::plain("source", text)),
            ),
            _ => body.child(tr("Leere Datei.")),
        }
    }
}
