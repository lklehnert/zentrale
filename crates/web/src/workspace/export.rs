//! Package the authenticated snapshot and embedded Rust viewer as a single file.
//! The compressed payload stays in an inert data block.
use super::*;
use crate::browser::{request_json, window};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Blob, BlobPropertyBag, HtmlAnchorElement, RequestInit, RequestRedirect, Response, Url,
    js_sys::{Array, Uint8Array},
};

#[wasm_bindgen]
extern "C" {
    type CompressionStream;
    #[wasm_bindgen(constructor, catch)]
    fn new(format: &str) -> Result<CompressionStream, JsValue>;
}

impl Workspace {
    pub(super) fn export(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        if self.private.is_some() || !valid_id(&agent.id) {
            return;
        }
        let id = agent.id.clone();
        let body = activity::panel(tr("Als HTML exportieren"));
        let status = forms::append(
            &body,
            "p",
            tr("Verlauf und Anhänge werden für die Offline-Ansicht vorbereitet …"),
        );
        spawn_local(async move {
            let prefs = crate::appearance::current();
            let result = archive(&id, prefs.locale(), prefs.theme(), prefs.diagnostics).await;
            if !status.is_connected() {
                return;
            }
            match result {
                Ok((file, name)) => {
                    if save(&file, &name).is_ok() {
                        forms::close();
                        return;
                    }
                }
                Err(error) if error.is_string() => {
                    status.set_text_content(error.as_string().as_deref());
                    return;
                }
                Err(_) => (),
            }
            status.set_text_content(Some(tr("HTML-Export fehlgeschlagen.")));
        })
    }
}

#[wasm_bindgen]
pub async fn download_transcript(
    id: &str,
    locale: &str,
    theme: &str,
    diagnostics: bool,
) -> Result<(), JsValue> {
    let (file, name) = archive(id, locale, theme, diagnostics).await?;
    save(&file, &name)
}

async fn archive(
    id: &str,
    locale: &str,
    theme: &str,
    diagnostics: bool,
) -> Result<(Blob, String), JsValue> {
    if !valid_id(id) || !matches!(locale, "de" | "en") || !matches!(theme, "light" | "dark") {
        return Err(JsValue::NULL);
    }
    let mut snapshot = request_json(
        &format!("/transcript-export/{id}"),
        "application/json",
        &JsValue::UNDEFINED,
    )
    .await?;
    if snapshot["version"] != 1 || !snapshot["threads"][0].is_object() {
        return Err(JsValue::NULL);
    }
    let name = forms::text(&snapshot["threads"][0], "name")
        .trim()
        .chars()
        .take(120)
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect::<String>();
    snapshot["preferences"] = json!({"locale":locale,"theme":theme,"showDiagnostics":diagnostics});
    let options = RequestInit::new();
    options.set_redirect(RequestRedirect::Error);
    let response: Response = JsFuture::from(
        window().fetch_with_str_and_init("/assets/transcript-viewer.html", &options),
    )
    .await?
    .dyn_into()?;
    if !response.ok() {
        return Err(JsValue::NULL);
    }
    let template = JsFuture::from(response.text()?)
        .await?
        .as_string()
        .ok_or(JsValue::NULL)?;
    let (begin, end) = template
        .split_once(">__ZENTRALE_TRANSCRIPT_GZIP__</script>")
        .ok_or(JsValue::NULL)?;
    let source = Blob::new_with_str_sequence(&Array::of1(&snapshot.to_string().into()))?;
    drop(snapshot);
    let gzip = CompressionStream::new("gzip")?;
    let stream = source.stream().pipe_through(gzip.unchecked_ref());
    let response = Response::new_with_opt_readable_stream(Some(&stream))?;
    let bytes = Uint8Array::new(&JsFuture::from(response.array_buffer()?).await?);
    let data = if web_sys::js_sys::Reflect::has(&bytes, &"toBase64".into())? {
        bytes.to_base64().into()
    } else {
        let binary = bytes
            .to_vec()
            .into_iter()
            .map(char::from)
            .collect::<String>();
        JsValue::from_str(&window().btoa(&binary)?)
    };
    let parts = Array::of3(
        &format!("{begin}>").into(),
        &data,
        &format!("</script>{end}").into(),
    );
    let settings = BlobPropertyBag::new();
    settings.set_type("text/html;charset=utf-8");
    Ok((
        Blob::new_with_str_sequence_and_options(&parts, &settings)?,
        name,
    ))
}

fn save(file: &Blob, name: &str) -> Result<(), JsValue> {
    let link: HtmlAnchorElement = window()
        .document()
        .unwrap()
        .create_element("a")?
        .dyn_into()?;
    link.set_download(&format!(
        "{}.html",
        if name.is_empty() { "Zentrale" } else { name }
    ));
    let url = Url::create_object_url_with_blob(file)?;
    link.set_href(&url);
    link.click();
    let revoke = Closure::once_into_js(move || {
        let _ = Url::revoke_object_url(&url);
    });
    window()
        .set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), 60000)?;
    Ok(())
}
