use super::*;
mod native;
mod pane;
use gpui_kit::component::{
    attachment::{
        Attachment as KitAttachment, AttachmentActions, AttachmentContent, AttachmentDescription,
        AttachmentGroup, AttachmentMedia, AttachmentTitle,
    },
    button::Button,
};
use web_sys::File;

const ERROR: &str = "Die Vorschau ist nicht verfügbar. Du kannst die Datei herunterladen.";
const CARD_WIDTH: f32 = 194.;
const CARD_GAP: f32 = 8.;

enum Source {
    Delivered(String),
    Draft(File, bool),
    Private(String),
}

impl Source {
    fn private(&self) -> bool {
        matches!(self, Self::Private(_) | Self::Draft(_, true))
    }

    fn show(self, name: &str, kind: Preview) {
        if matches!(kind, Preview::Gaeb | Preview::Markdown)
            || kind == Preview::Text
                && !self.private()
                && name.to_ascii_lowercase().ends_with(".xml")
        {
            native::open(self, name, kind);
            return;
        }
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
            frame.set_title(&format!("Euro-Office ({name})"));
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
        if forms::is_open() {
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

fn file_glyph(name: &str, mime: &str) -> (Glyph, Tone) {
    const BLUE: Tone = (0x24639a, 0x92c9fc);
    const GREEN: Tone = (0x177658, 0x81d8ac);
    const AMBER: Tone = (0x8c5c15, 0xeec582);
    const ROSE: Tone = (0xb33755, 0xff9eae);
    let name = name.to_ascii_lowercase();
    let mime = mime
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    match ext {
        _ if crate::gaeb::matches(&name, &mime) => (Glyph::ClipboardList, GREEN),
        "pdf" => (Glyph::FileText, ROSE),
        "md" | "markdown" | "mdown" => (Glyph::NotebookText, ACCENT),
        "doc" | "docx" | "odt" | "rtf" => (Glyph::FileType, BLUE),
        "csv" | "tsv" | "xls" | "xlsx" | "ods" => (Glyph::FileSpreadsheet, GREEN),
        "ppt" | "pptx" | "odp" => (Glyph::Presentation, AMBER),
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "rar" => (Glyph::FileArchive, AMBER),
        "json" | "jsonc" | "jsonl" => (Glyph::FileBraces, AMBER),
        _ if mime == "application/pdf" => (Glyph::FileText, ROSE),
        _ if mime == "text/markdown" => (Glyph::NotebookText, ACCENT),
        _ if mime.starts_with("image/")
            || matches!(
                ext,
                "svg" | "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" | "avif"
            ) =>
        {
            (Glyph::FileImage, ACCENT)
        }
        _ if mime.starts_with("audio/")
            || matches!(ext, "mp3" | "wav" | "flac" | "ogg" | "m4a") =>
        {
            (Glyph::FileMusic, ROSE)
        }
        _ if mime.starts_with("video/")
            || matches!(ext, "mp4" | "webm" | "mov" | "avi" | "mkv") =>
        {
            (Glyph::FilePlay, ACCENT)
        }
        _ if crate::preview::is_source(&name, ext, &mime) => (Glyph::FileCode, BLUE),
        _ if mime.starts_with("text/") || matches!(ext, "txt" | "log" | "rst") => {
            (Glyph::FileText, MUTED)
        }
        _ => (Glyph::File, MUTED),
    }
}

fn size_label(size: f64) -> String {
    if size < 1024. {
        format!("{size} B")
    } else if size < 1_048_576. {
        format!("{:.1} KiB", size / 1024.)
    } else {
        format!("{:.1} MiB", size / 1_048_576.)
    }
}

pub(super) fn attachment_row(id: impl Into<gpui_kit::ElementId>) -> AttachmentGroup {
    AttachmentGroup::new(id)
        .gap(px(CARD_GAP))
        .with_edge_fade(color(BACKGROUND))
}

fn file_card(id: &str, name: &str, mime: &str, size: Option<f64>) -> KitAttachment {
    let (glyph, tone) = file_glyph(name, mime);
    KitAttachment::new()
        .id(SharedString::from(id.to_owned()))
        .xsmall()
        .w(px(CARD_WIDTH))
        .tooltip(name.to_owned())
        .media(AttachmentMedia::new().child(icon(glyph, 16., tone)))
        .content(
            AttachmentContent::new()
                .title(AttachmentTitle::new(name.to_owned()).text_size(px(12.)))
                .when_some(size, |content, size| {
                    content.description(AttachmentDescription::new(size_label(size)))
                }),
        )
}

fn attachment_action(
    id: &str,
    name: &str,
    label: &'static str,
    glyph: Glyph,
    cx: &mut Context<Workspace>,
    click: impl Fn(&mut Workspace) + 'static,
) -> Button {
    control(format!("attachment/{id}/{label}"), cx, click)
        .ghost()
        .xsmall()
        .size(px(26.))
        .p_0()
        .icon(icon(glyph, 14., MUTED))
        .tooltip(label)
        .accessibility_label(format!("{label}, {name}"))
}

fn file_controls(
    mut card: KitAttachment,
    id: &str,
    name: &str,
    preview: Option<impl Fn(&mut Workspace) + Clone + 'static>,
    secondary: Button,
    cx: &mut Context<Workspace>,
) -> KitAttachment {
    let mut actions = AttachmentActions::new().gap_0();
    if let Some(preview) = preview {
        actions = actions.child(attachment_action(
            id,
            name,
            tr("Ansehen"),
            Glyph::Eye,
            cx,
            preview.clone(),
        ));
        card = card
            .cursor_pointer()
            .on_click(cx.listener(move |workspace, _, _, _| preview(workspace)));
    }
    card.actions(actions.child(secondary))
}

impl Workspace {
    pub(super) fn message_attachments(
        &self,
        owner: &str,
        message: &Message,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::Div> {
        let count = message.attachments.len();
        let id = format!("message-attachments/{}", message.id);
        let (cards, width) = if count > 0 {
            let cards = attachment_row(id).children(
                message
                    .attachments
                    .iter()
                    .map(|file| self.delivered_attachment(owner, file, cx)),
            );
            (
                cards,
                count as f32 * CARD_WIDTH + (count - 1) as f32 * CARD_GAP,
            )
        } else {
            let (name, size) = message.delivery.as_ref()?.file.as_ref()?;
            let card = file_card(&message.id, name, "", Some(*size as f64));
            (attachment_row(id).child(card), CARD_WIDTH)
        };
        Some(div().w(px(width)).max_w_full().min_w_0().child(cards))
    }

    fn delivered_attachment(
        &self,
        owner: &str,
        file: &Attachment,
        cx: &mut Context<Self>,
    ) -> KitAttachment {
        let (owner, key, name) = (owner.to_owned(), file.id.clone(), file.name.clone());
        if self.archive.is_some() {
            let path = format!("/attachments/{owner}/{key}");
            let card = file_card(
                &key,
                &name,
                &file.mime_type,
                file.size.map(|size| size as f64),
            );
            if !export::has_attachment(&path) {
                return card.tooltip(format!("{name} · {}", tr("Nicht im Export enthalten")));
            }
            let preview = export::preview_image(&file.mime_type).map(|format| {
                let path = path.clone();
                move |workspace: &mut Workspace| workspace.preview_archive_image(&path, format)
            });
            let download = attachment_action(
                &key,
                &name,
                tr("Herunterladen"),
                Glyph::Download,
                cx,
                move |_| {
                    export::download_attachment(&path);
                },
            );
            return file_controls(card, &key, &name, preview, download, cx);
        }
        let preview = file.preview(self.private.is_some()).map(|kind| {
            let (owner, key, name) = (owner.clone(), key.clone(), name.clone());
            move |workspace: &mut Workspace| workspace.preview_file(&owner, &key, &name, kind)
        });
        let download_file =
            attachment_action(&key, &name, tr("Herunterladen"), Glyph::Download, cx, {
                let (key, name) = (key.clone(), name.clone());
                move |workspace| {
                    if let Some(private) = &workspace.private {
                        if private.owner == owner {
                            private.save(&key, &name);
                        }
                    } else {
                        download(&owner, &key);
                    }
                }
            });
        file_controls(
            file_card(
                &key,
                &name,
                &file.mime_type,
                file.size.map(|size| size as f64),
            ),
            &key,
            &name,
            preview,
            download_file,
            cx,
        )
    }

    pub(super) fn draft_attachment(
        &self,
        owner: &str,
        file: &Upload,
        cx: &mut Context<Self>,
    ) -> KitAttachment {
        let (owner, id) = (owner.to_owned(), file.id.clone());
        let name = file.file.name();
        let mime = file.file.type_();
        let private = owner.starts_with("private/");
        let preview = Attachment::kind(&name, &mime, private).map(|kind| {
            let owner = owner.clone();
            let file = file.file.clone();
            move |workspace: &mut Workspace| {
                if workspace.web.draft().0 == owner {
                    Source::Draft(file.clone(), private).show(&file.name(), kind);
                }
            }
        });
        let locked = self.pending.is_some() || self.private.as_ref().is_some_and(|p| p.locked());
        let remove = attachment_action(
            &file.id,
            &name,
            tr("Entfernen"),
            Glyph::X,
            cx,
            move |workspace| {
                if let Some(private) = &mut workspace.private {
                    if private.owner == owner && !private.locked() {
                        private.uploads.retain(|file| file.id != id);
                    }
                } else if workspace.pending.is_none()
                    && let Some(files) = workspace.uploads.get_mut(&owner)
                {
                    files.retain(|file| file.id != id);
                    workspace.error = None;
                }
            },
        )
        .disabled(locked)
        .when(locked, |button| button.cursor_default());
        file_controls(
            file_card(&file.id, &name, &mime, Some(file.file.size())),
            &file.id,
            &name,
            preview,
            remove,
            cx,
        )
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
}
