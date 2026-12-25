//! File content is owned by a single dialog. Closing it aborts the fetch,
// detaches the viewer and releases draft URLs and editor resources.
use super::{Source, document_control};
use crate::{
    appearance::{current, label as tr},
    browser::window,
    conversation::Attachment,
    document::{self, Document},
    forms::{self, append},
    gaeb::GaebViewer,
    preview::{Preview, gaeb_root},
};
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, AbortSignal, Blob, Element, File, HtmlIFrameElement, HtmlImageElement,
    RequestInit, RequestRedirect, Response, ScrollIntoViewOptions, ScrollLogicalPosition, Url,
    UrlSearchParams,
    js_sys::{Function, Uint8Array, encode_uri_component},
};
use zentrale_engine::attachments::workspace_limit;

const ERROR: &str = "Die Datei konnte nicht geladen werden.";
const LARGE: &str = "Die Datei ist zu groß für die Vorschau.";
const PRIVATE_LIMIT: usize = 192 * 1024;
type Result<T> = std::result::Result<T, &'static str>;

#[wasm_bindgen]
pub struct FilePreview {
    life: AbortController,
    content: Rc<std::cell::RefCell<Resources>>,
}

#[derive(Default)]
struct Resources {
    url: Option<String>,
    viewer: Option<GaebViewer>,
}

impl Drop for FilePreview {
    fn drop(&mut self) {
        self.life.abort();
        let Resources { url, .. } = self.content.take();
        if let Some(url) = url {
            let _ = Url::revoke_object_url(&url);
        }
    }
}

struct Pane {
    host: Element,
    document: Document,
    signal: AbortSignal,
    content: Rc<std::cell::RefCell<Resources>>,
    notify: Option<Function>,
}

#[derive(serde::Deserialize)]
struct Options {
    name: String,
    url: String,
    mime: Option<String>,
    size: Option<u64>,
    line: Option<u32>,
}

fn classify(name: &str, mime: Option<&str>) -> Option<Preview> {
    match mime {
        Some(mime) => Attachment::kind(name, mime, false),
        None => Preview::workspace(name),
    }
}

#[wasm_bindgen]
pub fn preview_type(name: &str, mime: Option<String>) -> Option<String> {
    classify(name, mime.as_deref()).map(|kind| kind.request().to_owned())
}

#[wasm_bindgen]
pub fn file_preview(
    host: Element,
    data: &str,
    local: Option<File>,
    notify: Function,
) -> std::result::Result<FilePreview, JsValue> {
    let Options {
        name,
        url,
        mime,
        size,
        line,
    } = serde_json::from_str(data).map_err(|_| JsValue::NULL)?;
    let kind = classify(&name, mime.as_deref()).ok_or(JsValue::NULL)?;
    let source = if let Some(file) = local {
        Source::Draft(file, false)
    } else if mime.is_some() && url.starts_with("/attachments/") {
        Source::Delivered(url)
    } else if mime.is_none() && url.starts_with("/workspace-file/") {
        Source::workspace(&url, kind)
    } else {
        return Err(JsValue::NULL);
    };
    Ok(source.mount(
        host,
        &name,
        kind,
        Document {
            line,
            ..Document::default()
        },
        size,
        Some(notify),
    ))
}

impl Source {
    pub(super) fn workspace(url: &str, kind: Preview) -> Self {
        Self::Delivered(format!("{url}&preview={}", kind.request()))
    }
    pub(super) fn mount(
        self,
        host: Element,
        name: &str,
        kind: Preview,
        document: Document,
        size: Option<u64>,
        notify: Option<Function>,
    ) -> FilePreview {
        host.set_text_content(None);
        host.class_list().add_1("file-content").unwrap();
        let status = append(&host, "div", "");
        status.set_class_name("file-loading");
        status.set_attribute("role", "status").unwrap();
        append(&status, "i", "")
            .set_attribute("data-slot", "spinner")
            .unwrap();
        append(&status, "span", tr("Datei wird geladen …"));
        let viewer = FilePreview {
            life: AbortController::new().unwrap(),
            content: Rc::default(),
        };
        let pane = Pane {
            host,
            document,
            signal: viewer.life.signal(),
            content: viewer.content.clone(),
            notify,
        };
        let name = name.to_owned();
        spawn_local(async move {
            let result = pane.present(self, &name, kind, size).await;
            if pane.signal.aborted() {
                return;
            }
            match result {
                Ok(()) if kind == Preview::Pdf => (),
                Ok(()) => status.remove(),
                Err(label) => {
                    pane.host.set_text_content(None);
                    append(&pane.host, "p", tr(label))
                        .set_attribute("role", "alert")
                        .unwrap();
                }
            }
        });
        viewer
    }

    async fn blob(self, signal: &AbortSignal, limit: usize) -> Result<Blob> {
        match self {
            Self::Delivered(url) => {
                let options = RequestInit::new();
                options.set_signal(Some(signal));
                options.set_redirect(RequestRedirect::Error);
                let response: Response =
                    JsFuture::from(window().fetch_with_str_and_init(&url, &options))
                        .await
                        .map_err(|_| ERROR)?
                        .unchecked_into();
                if !response.ok() {
                    return Err(match response.status() {
                        413 => LARGE,
                        404 if url.starts_with("/workspace-file/") => {
                            "Die Datei wurde im Projekt nicht gefunden."
                        }
                        _ => ERROR,
                    });
                }
                if response
                    .headers()
                    .get("content-length")
                    .ok()
                    .flatten()
                    .and_then(|s| s.parse::<usize>().ok())
                    .is_some_and(|n| n > limit)
                {
                    return Err(LARGE);
                }
                let blob = JsFuture::from(response.blob().map_err(|_| ERROR)?)
                    .await
                    .map_err(|_| ERROR)?;
                Ok(blob.unchecked_into())
            }
            Self::Draft(file, _) => Ok(file.into()),
            Self::Private(_) => Err(ERROR),
        }
    }

    async fn bytes(
        self,
        signal: &AbortSignal,
        limit: usize,
        clip: bool,
    ) -> Result<(Vec<u8>, bool)> {
        if let Self::Private(data) = self {
            let slice = data
                .get(..data.len().min(limit.div_ceil(3) * 4))
                .ok_or(ERROR)?;
            let raw = window().atob(slice).map_err(|_| ERROR)?;
            let mut bytes = raw
                .chars()
                .take(limit + 1)
                .map(|c| c as u8)
                .collect::<Vec<_>>();
            let truncated = data.len() > slice.len() || bytes.len() > limit;
            bytes.truncate(limit);
            return Ok((bytes, truncated));
        }
        let blob = self.blob(signal, limit).await?;
        let truncated = blob.size() > limit as f64;
        let part = if truncated && clip {
            blob.slice_with_f64_and_f64(0., limit as f64)
                .map_err(|_| ERROR)?
        } else if truncated {
            return Err(LARGE);
        } else {
            blob
        };
        let data = JsFuture::from(part.array_buffer())
            .await
            .map_err(|_| ERROR)?;
        if signal.aborted() {
            return Err(ERROR);
        }
        Ok((Uint8Array::new(&data).to_vec(), truncated))
    }
}

impl Pane {
    fn object_url(&self, blob: &Blob) -> Result<String> {
        if self.signal.aborted() {
            return Err(ERROR);
        }
        let url = Url::create_object_url_with_blob(blob).map_err(|_| ERROR)?;
        self.content.borrow_mut().url = Some(url.clone());
        Ok(url)
    }
    async fn present(
        &self,
        source: Source,
        name: &str,
        kind: Preview,
        size: Option<u64>,
    ) -> Result<()> {
        if self.signal.aborted() {
            return Err(ERROR);
        }
        let private = matches!(source, Source::Private(_) | Source::Draft(_, true));
        let clip = private && kind == Preview::Text;
        let limit = if clip {
            PRIVATE_LIMIT
        } else {
            workspace_limit(kind.request()) as usize
        };
        if size.is_some_and(|s| s > limit as u64) {
            return Err(LARGE);
        }
        match kind {
            Preview::Pdf if !private => {
                let url = match source {
                    Source::Draft(file, false) => {
                        format!("{}#{}", self.object_url(&file)?, encode_uri_component(name))
                    }
                    Source::Delivered(url) => url,
                    _ => return Err(ERROR),
                };
                self.pdf(name, &url)?;
                return Ok(());
            }
            Preview::Image(mime) => {
                let url = match source {
                    Source::Private(data) => format!("data:{mime};base64,{data}"),
                    Source::Delivered(url) if url.starts_with("/attachments/") => url,
                    source => {
                        let blob = source.blob(&self.signal, limit).await?;
                        if blob.size() > limit as f64 {
                            return Err(LARGE);
                        }
                        self.object_url(&blob)?
                    }
                };
                let image: HtmlImageElement = append(&self.host, "img", "").unchecked_into();
                image.set_alt(name);
                image.set_src(&url);
                JsFuture::from(image.decode()).await.map_err(|_| ERROR)?;
                return Ok(());
            }
            Preview::Pdf | Preview::Office(_) => return Err(ERROR),
            _ => (),
        }
        let (bytes, truncated) = source.bytes(&self.signal, limit, clip).await?;
        if self.signal.aborted() {
            return Err(ERROR);
        }
        if kind == Preview::Gaeb
            || (!private && name.to_ascii_lowercase().ends_with(".xml") && gaeb_root(&bytes))
        {
            if truncated {
                return Err(LARGE);
            }
            let viewer = GaebViewer::new(self.host.clone(), name, &bytes, !current().english)
                .map_err(|_| "Diese GAEB-Datei ist ungültig oder wird nicht unterstützt.")?;
            self.content.borrow_mut().viewer = Some(viewer);
            return Ok(());
        }
        let mut text =
            String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
                .into_owned();
        if truncated {
            text.push_str("\n\n");
            text.push_str(tr("… Vorschau gekürzt"))
        }
        if text.is_empty() {
            append(&self.host, "p", tr("Leere Datei."));
        } else if kind == Preview::Markdown && !private {
            if let Some(notify) = &self.notify {
                let _ = notify.call1(&JsValue::NULL, &text.into());
            } else {
                self.document.render(&self.host, &text, document_control);
            }
        } else {
            let pre = append(&self.host, "pre", &text);
            if let Some(line) = self.document.line {
                document::plain_text(&pre, &text, line)
            }
            if !private && (matches!(kind, Preview::Code(_)) || text.starts_with("#!")) {
                let host = append(&self.host, "div", "");
                host.set_class_name("code-editor");
                let hint = if let Preview::Code(language) = kind {
                    language
                } else {
                    ""
                };
                if view_code(&host, &pre, name, hint, current().locale(), &self.signal)
                    .await
                    .is_ok()
                {
                    pre.remove();
                } else {
                    host.remove();
                }
            }
        }
        if let Ok(Some(mark)) = self.host.query_selector("[data-line]") {
            let options = ScrollIntoViewOptions::new();
            options.set_block(ScrollLogicalPosition::Center);
            mark.scroll_into_view_with_scroll_into_view_options(&options);
        }
        Ok(())
    }

    fn pdf(&self, name: &str, url: &str) -> Result<()> {
        let params = UrlSearchParams::new().map_err(|_| ERROR)?;
        params.set("file", url);
        let frame: HtmlIFrameElement = append(&self.host, "iframe", "").unchecked_into();
        frame.set_title(name);
        frame.set_inert(true);
        let notify = self.notify.clone();
        let host = self.host.clone();
        let show = frame.clone();
        let signal = self.signal.clone();
        let update = Closure::<dyn Fn(bool)>::new(move |dismiss: bool| {
            if signal.aborted() || !host.is_connected() {
                return;
            }
            if dismiss {
                if let Some(callback) = &notify {
                    let _ = callback.call0(&JsValue::NULL);
                } else {
                    forms::close()
                }
            } else {
                show.set_inert(false);
                if let Ok(Some(status)) = host.query_selector(".file-loading") {
                    status.remove()
                }
            }
        })
        .into_js_value();
        pdf_events(&frame, &self.signal, update.unchecked_ref());
        frame.set_src(&format!("/pdfjs/web/viewer.html?{}", params.to_string()));
        Ok(())
    }
}

// PDF.js publishes its application through a parent-document event, before
// iframe load. The event bus and password dialog belong to that frame only.
#[wasm_bindgen(inline_js = r#"
export function pdf_events(frame,signal,update) {
  const ready=()=>update(false);
  const escape=e=>{
    if (e.key==="Escape" && !e.repeat && !frame.contentDocument?.querySelector("dialog[open]"))
      setTimeout(()=>{if(!signal.aborted && !e.defaultPrevented) update(true)},0);
  };
  const listen=()=>frame.contentWindow?.addEventListener("keydown",escape,{signal,capture:true});
  document.addEventListener("webviewerloaded",async e=>{
    const view=frame.contentWindow;
    if(!view || view!==e.detail?.source || !view.PDFViewerApplication) return;
    listen();
    const app=view.PDFViewerApplication;
    const prompt=view.document.getElementById("passwordDialog");
    prompt?.addEventListener("toggle",()=>{if(prompt.open) ready()},{signal});
    try { await app.initializedPromise } catch { ready();return }
    if(signal.aborted) return;
    for(const event of ["pagerendered","documenterror"]){
      app.eventBus.on(event,ready);
      signal.addEventListener("abort",()=>app.eventBus.off(event,ready),{once:true});
    }
  },{signal});
  frame.addEventListener("load",()=>{
    if(frame.contentWindow?.location.href==="about:blank") return;
    listen();
    if(!frame.contentWindow?.PDFViewerApplication) ready();
  },{signal});
}
export async function view_code(host,plain,name,hint,locale,signal) {
  const {mountEditor}=await import("/code-editor.js");
  await mountEditor(host,{locale,name,text:plain.textContent,line:Number(plain.querySelector("mark")?.dataset.line),
    language:hint,dark:document.documentElement.classList.contains("dark")},signal);
  signal.throwIfAborted();
}
"#)]
extern "C" {
    fn pdf_events(frame: &HtmlIFrameElement, signal: &AbortSignal, notify: &Function);
    #[wasm_bindgen(catch)]
    async fn view_code(
        host: &Element,
        plain: &Element,
        name: &str,
        hint: &str,
        locale: &str,
        signal: &AbortSignal,
    ) -> std::result::Result<JsValue, JsValue>;
}
