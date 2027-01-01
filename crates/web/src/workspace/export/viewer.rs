//! Read-only entry point for the same GPUI transcript used by a live chat.
use super::super::*;
use crate::appearance::{Display, ThemePreference};
use base64ct::{Base64, Encoding};
use gpui_kit::{
    Anchor, Image, ImageFormat,
    component::{
        WindowExt as _,
        dialog::{DialogClose, DialogFooter},
        menu::{DropdownMenu as _, PopupMenuItem},
    },
    img,
};
use serde::Deserialize;
use std::{cell::OnceCell, sync::Arc};
use web_sys::{
    Blob,
    js_sys::{Array, Uint8Array},
};

const PAGE: usize = 100;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    version: u8,
    #[serde(default)]
    project_name: String,
    #[serde(default)]
    preferences: Value,
    threads: Vec<Thread>,
    #[serde(default)]
    attachments: HashMap<String, HashMap<String, Option<String>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thread {
    id: String,
    name: String,
    #[serde(default)]
    parent_id: String,
    goal: Option<Goal>,
    messages: Vec<Message>,
}

struct Embedded {
    name: String,
    content: String,
}

thread_local! {
    static FILES: OnceCell<HashMap<String, Embedded>> = const { OnceCell::new() };
}

fn attachment<T>(url: &str, read: impl FnOnce(&Embedded) -> T) -> Option<T> {
    let path = url.split_once('?').map_or(url, |(path, _)| path);
    FILES.with(|files| files.get()?.get(path).map(read))
}

pub(in crate::workspace) fn has_attachment(path: &str) -> bool {
    attachment(path, |_| ()).is_some()
}

pub(in crate::workspace) fn download_attachment(path: &str) -> bool {
    attachment(path, |file| {
        if let Ok(bytes) = Base64::decode_vec(&file.content)
            && let Ok(blob) =
                Blob::new_with_u8_array_sequence(&Array::of1(&Uint8Array::from(bytes.as_slice())))
        {
            let _ = super::save(&blob, &file.name);
        }
    })
    .is_some()
}

pub(in crate::workspace) fn preview_image(mime: &str) -> Option<ImageFormat> {
    match mime {
        "image/png" => Some(ImageFormat::Png),
        "image/jpeg" => Some(ImageFormat::Jpeg),
        "image/webp" => Some(ImageFormat::Webp),
        "image/gif" => Some(ImageFormat::Gif),
        _ => None,
    }
}

pub(in crate::workspace) struct Viewer {
    threads: Vec<Thread>,
    labels: Vec<String>,
    project_name: String,
    index: usize,
    shown: usize,
}

impl Viewer {
    fn new(snapshot: Snapshot) -> Self {
        let mut files = HashMap::new();
        let mut payloads = snapshot.attachments;
        for thread in &snapshot.threads {
            let Some(mut embedded) = payloads.remove(&thread.id) else {
                continue;
            };
            for file in thread
                .messages
                .iter()
                .flat_map(|message| &message.attachments)
            {
                if let Some(content) = embedded.remove(&file.id).flatten() {
                    files.insert(
                        format!("/attachments/{}/{}", thread.id, file.id),
                        Embedded {
                            name: file.name.clone(),
                            content,
                        },
                    );
                }
            }
        }
        FILES.with(|stored| {
            let _ = stored.set(files);
        });
        let mut depth = HashMap::new();
        let labels = snapshot
            .threads
            .iter()
            .map(|thread| {
                let parent = depth
                    .get(&thread.parent_id)
                    .map_or(0, |n: &usize| (n + 1).min(16));
                depth.insert(thread.id.clone(), parent);
                format!("{}{}", "› ".repeat(parent), thread.name)
            })
            .collect();
        let mut threads = snapshot.threads;
        for thread in &mut threads {
            thread.messages.reverse();
        }
        Self {
            threads,
            labels,
            project_name: snapshot.project_name,
            index: 0,
            shown: PAGE,
        }
    }
}

#[wasm_bindgen]
pub fn open_transcript(source: &str) -> Result<(), JsValue> {
    let snapshot: Snapshot = serde_json::from_str(source).map_err(|_| "Invalid transcript")?;
    if snapshot.version != 1 || snapshot.threads.is_empty() {
        return Err("Invalid transcript version".into());
    }
    Display {
        english: snapshot.preferences["locale"] == "en",
        preference: ThemePreference::from_saved(snapshot.preferences["theme"].as_str()),
        diagnostics: snapshot.preferences["showDiagnostics"] == true,
    }
    .apply();
    let doc = crate::browser::window().document().unwrap();
    doc.set_title(&format!("{} (Zentrale)", snapshot.threads[0].name));
    let viewer = Viewer::new(snapshot);
    gpui_kit::platform::web_init();
    gpui_kit::platform::single_threaded_web()
        .with_assets(ChatAssets)
        .run(move |cx: &mut App| {
            init_ui(cx);
            gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                dialogs::install(window, cx);
                response::install_copy(window, cx);
                if let Some(startup) = doc.get_element_by_id("startup") {
                    startup.remove();
                }
                cx.new(|_| Workspace {
                    archive: Some(viewer),
                    ..Default::default()
                })
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    Ok(())
}

impl Workspace {
    pub(in crate::workspace) fn render_archive(
        &self,
        width: f32,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let viewer = self.archive.as_ref().unwrap();
        let thread = &viewer.threads[viewer.index];
        let messages = &thread.messages[thread.messages.len().saturating_sub(viewer.shown)..];
        self.web.transcript(messages, None);
        let gutter = ((width - 760.) * 0.5).max(16.);
        let labels = viewer.labels.clone();
        let current = viewer.index;
        let entity = cx.weak_entity();
        let more = messages.len() < thread.messages.len();
        let shown = viewer.shown;
        let history = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .px(px(gutter))
            .py_4()
            .gap_2()
            .when(more, |history| {
                let scroll = self.scroll.clone();
                let pagination = cx.weak_entity();
                let app = cx.to_async();
                history.on_children_prepainted(move |_, _, _| {
                    if scroll.max_offset().y + scroll.offset().y <= px(160.) {
                        let (pagination, mut app) = (pagination.clone(), app.clone());
                        wasm_bindgen_futures::spawn_local(async move {
                            let _ = pagination.update(&mut app, |workspace, cx| {
                                if let Some(archive) = workspace.archive.as_mut()
                                    && archive.index == current
                                    && archive.shown == shown
                                {
                                    archive.shown += PAGE;
                                    cx.notify();
                                }
                            });
                        });
                    }
                })
            })
            .id("archive-transcript")
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .when(messages.is_empty(), |history| {
                history.child(
                    div()
                        .text_color(color(MUTED))
                        .child(tr("Noch keine Nachrichten.")),
                )
            });
        let history = self.message_rows(history, &thread.id, messages, false, None, cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px(px(gutter))
                    .py_3()
                    .border_b_1()
                    .border_color(color(LINE))
                    .child(div().text_xs().text_color(color(MUTED)).child(
                        if viewer.project_name.is_empty() {
                            tr("HTML-Export").to_owned()
                        } else {
                            viewer.project_name.clone()
                        },
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(20.))
                                    .font_weight(gpui_kit::FontWeight::BOLD)
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .child(thread.name.clone()),
                            )
                            .when(labels.len() > 1, |header| {
                                header.child(
                                    kit_button("archive-threads")
                                        .ghost()
                                        .compact()
                                        .icon(Glyph::ChevronDown)
                                        .accessibility_label(tr("Thread auswählen"))
                                        .dropdown_menu_with_anchor(
                                            Anchor::TopRight,
                                            move |mut menu, _, _| {
                                                for (index, label) in labels.iter().enumerate() {
                                                    let entity = entity.clone();
                                                    menu = menu.item(
                                                        PopupMenuItem::new(label.clone())
                                                            .checked(index == current)
                                                            .on_click(move |_, _, cx| {
                                                                let _ = entity.update(
                                                                    cx,
                                                                    |workspace, cx| {
                                                                        let viewer = workspace
                                                                            .archive
                                                                            .as_mut()
                                                                            .unwrap();
                                                                        viewer.index = index;
                                                                        viewer.shown = PAGE;
                                                                        workspace
                                                                            .scroll
                                                                            .set_offset(
                                                                                Default::default(),
                                                                            );
                                                                        workspace.activities.bind(
                                                                            &viewer.threads[index]
                                                                                .id,
                                                                        );
                                                                        cx.notify();
                                                                    },
                                                                );
                                                            }),
                                                    );
                                                }
                                                menu
                                            },
                                        ),
                                )
                            }),
                    ),
            )
            .when_some(
                thread.goal.as_ref().filter(|goal| {
                    !matches!(
                        goal.status.as_str(),
                        "complete" | "cancelled" | "superseded"
                    )
                }),
                |root, goal| {
                    root.child(
                        div()
                            .px(px(gutter))
                            .py_2()
                            .text_sm()
                            .text_color(color(MUTED))
                            .bg(color(TINT))
                            .child(goal.objective.clone()),
                    )
                },
            )
            .child(history)
    }

    pub(in crate::workspace) fn preview_archive_image(&self, path: &str, format: ImageFormat) {
        let Some((name, Some(data))) = attachment(path, |file| {
            (file.name.clone(), Base64::decode_vec(&file.content).ok())
        }) else {
            return;
        };
        let source = Arc::new(Image::from_bytes(format, data));
        dialogs::in_window(move |window, cx| {
            window.open_dialog(cx, move |dialog, window, _| {
                let viewport = window.viewport_size();
                dialogs::surface(dialog)
                    .centered()
                    .width((viewport.width - px(36.)).min(px(960.)))
                    .title(name.clone())
                    .child(
                        img(source.clone())
                            .w_full()
                            .h((viewport.height - px(164.)).min(px(720.))),
                    )
                    .footer(
                        DialogFooter::new().child(
                            DialogClose::new().trigger(|button| button.label(tr("Schließen"))),
                        ),
                    )
            });
        });
    }
}
