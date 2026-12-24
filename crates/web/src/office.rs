//! One sandboxed editor per document. The converter and the editor load in
//! parallel. Only the matching opaque frame can complete the handshake.
use crate::{browser::window, conversation::office_editor};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, HtmlIFrameElement, MessageEvent, Url, Window,
    js_sys::{Function, Reflect},
};

#[wasm_bindgen(inline_js = "
const runtime = () => import('/office-runtime.js');
export async function officeRoot(){return (await runtime()).officeAssets()}
export async function fontsFor(child){
  const bytes = await (await runtime()).fonts().catch(()=>undefined);
  child.postMessage({type:'zentrale:office-fonts',bytes},'*')
}
export async function convert(source,extension,controller){
  const api=await runtime();
  controller.signal.throwIfAborted();
  return api.convertOfficeFile(source,extension,controller);
}
export async function display(child,data,init,open){
  (await runtime()).display(child,data,init,open)
}
export function invalidate(){runtime().then(api=>api.invalidateOfficeAssets()).catch(()=>{})}
")]
extern "C" {
    #[wasm_bindgen(catch,js_name=officeRoot)]
    async fn root() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch,js_name=fontsFor)]
    async fn fonts(child: Window) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn convert(
        source: JsValue,
        extension: &str,
        controller: AbortController,
    ) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn display(
        child: Window,
        data: JsValue,
        init: &str,
        open: &str,
    ) -> Result<JsValue, JsValue>;
    fn invalidate();
}

#[derive(Default)]
enum Document {
    #[default]
    Empty,
    Converting,
    Converted(String, JsValue),
    Sent,
    Finished,
}

struct Session {
    frame: HtmlIFrameElement,
    editor: String,
    locale: String,
    notify: Box<dyn Fn(&str)>,
    controller: AbortController,
    timer: Cell<i32>,
    started: Cell<bool>,
    document: RefCell<Document>,
}

#[wasm_bindgen]
pub struct OfficeViewer {
    session: Rc<Session>,
    listener: Closure<dyn Fn(MessageEvent)>,
}

#[wasm_bindgen]
impl OfficeViewer {
    #[wasm_bindgen(constructor)]
    pub fn new(
        frame: HtmlIFrameElement,
        editor: String,
        locale: String,
        update: Function,
    ) -> Result<OfficeViewer, JsValue> {
        Self::attach(frame, editor, locale, move |state| {
            let _ = update.call1(&JsValue::NULL, &state.into());
        })
    }
    pub fn open(&self, name: String, source: JsValue) {
        let s = &self.session;
        if !matches!(*s.document.borrow(), Document::Empty) {
            return;
        }
        s.document.replace(Document::Converting);
        if office_editor(&name) != Some(s.editor.as_str()) {
            s.finish("error");
            return;
        }
        let weak = Rc::downgrade(s);
        let timeout = Closure::once_into_js(move || {
            if let Some(s) = weak.upgrade() {
                s.finish("error")
            }
        });
        s.timer.set(
            window()
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    timeout.unchecked_ref(),
                    60_000,
                )
                .unwrap_or_default(),
        );
        let weak = Rc::downgrade(s);
        let request = s.controller.clone();
        spawn_local(async move {
            let extension = extension(&name);
            let result = convert(source, &extension, request).await;
            if let Some(s) = weak.upgrade()
                && matches!(*s.document.borrow(), Document::Converting)
            {
                if let Ok(data) = result {
                    s.document.replace(Document::Converted(name, data));
                    s.send()
                } else {
                    s.finish("error")
                }
            }
        });
    }
}
fn extension(name: &str) -> String {
    name.rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

impl OfficeViewer {
    pub fn attach(
        frame: HtmlIFrameElement,
        editor: String,
        locale: String,
        notify: impl Fn(&str) + 'static,
    ) -> Result<Self, JsValue> {
        if !matches!(
            editor.as_str(),
            "documenteditor" | "spreadsheeteditor" | "presentationeditor"
        ) {
            return Err("unknown viewer".into());
        }
        frame.set_attribute("sandbox", "allow-scripts")?;
        frame.set_referrer_policy("no-referrer");
        let s = Rc::new(Session {
            frame,
            editor,
            locale,
            notify: Box::new(notify),
            controller: AbortController::new()?,
            timer: Cell::default(),
            started: Cell::default(),
            document: RefCell::default(),
        });
        let weak = Rc::downgrade(&s);
        let listener = Closure::<dyn Fn(MessageEvent)>::new(move |e| {
            if let Some(s) = weak.upgrade() {
                s.receive(e)
            }
        });
        window().add_event_listener_with_callback("message", listener.as_ref().unchecked_ref())?;
        let weak = Rc::downgrade(&s);
        spawn_local(async move {
            let result = root().await;
            let Some(s) = weak.upgrade() else { return };
            let Ok(root) = result.and_then(|v| v.dyn_into::<Url>()) else {
                s.finish("error");
                return;
            };
            let path = format!("web-apps/apps/{}/main/index.html", s.editor);
            let Ok(entry) = Url::new_with_base(&path, &root.href()) else {
                s.finish("error");
                return;
            };
            let origin = window().location().origin().unwrap_or_default();
            if entry.origin() != origin {
                s.finish("error");
                return;
            }
            for (key, value) in [
                ("lang", s.locale.as_str()),
                ("parentOrigin", &origin),
                ("frameEditorId", "zentrale-office-preview"),
                ("sharedFonts", "1"),
                ("mode", "view"),
            ] {
                entry.search_params().set(key, value);
            }
            s.frame.set_src(&entry.href());
        });
        Ok(Self {
            session: s,
            listener,
        })
    }
}
impl Drop for OfficeViewer {
    fn drop(&mut self) {
        let _ = window()
            .remove_event_listener_with_callback("message", self.listener.as_ref().unchecked_ref());
        self.session.stop()
    }
}
impl Session {
    fn stop(&self) {
        window().clear_timeout_with_handle(self.timer.take());
        self.controller.abort();
        self.document.replace(Document::Finished);
    }
    fn finish(&self, result: &str) {
        if !matches!(*self.document.borrow(), Document::Finished) {
            self.stop();
            if result == "error" {
                invalidate();
            }
            (self.notify)(result)
        }
    }
    fn receive(self: &Rc<Self>, event: MessageEvent) {
        let Some(child) = self.frame.content_window() else {
            return;
        };
        if event.origin() != "null"
            || event
                .source()
                .as_ref()
                .is_none_or(|src| src.as_ref() as &JsValue != child.as_ref() as &JsValue)
        {
            return;
        }
        let data = event.data();
        let Some(raw) = data.as_string() else {
            if let Ok(kind) = Reflect::get(&data, &"type".into()) {
                if kind == "zentrale:office-fonts-request" {
                    spawn_local(async move {
                        let _ = fonts(child).await;
                    })
                } else if kind == "zentrale:office-dismiss" {
                    (self.notify)("dismiss")
                }
            }
            return;
        };
        if matches!(*self.document.borrow(), Document::Finished) {
            return;
        }
        let Ok(value) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        match value["event"].as_str().unwrap_or_default() {
            "onAppReady" if !self.started.replace(true) => {
                (self.notify)("loading");
                self.send();
            }
            "cryptPadSendMessageFromOO" if value["data"]["msg"]["type"] == "auth" => {
                let auth = json!({"command":"cryptPadMessageToOO","data":{"type":"auth","result":1,"sessionId":"local-preview","participants":[],"locks":[],"changes":[],"changesIndex":0,"indexUser":0,"licenseType":3}});
                let _ = child.post_message(&auth.to_string().into(), "*");
            }
            "onDocumentReady" if matches!(*self.document.borrow(), Document::Sent) => {
                self.finish("ready")
            }
            "onError" => self.finish("error"),
            _ => {}
        }
    }
    fn send(self: &Rc<Self>) {
        if !self.started.get() || !matches!(*self.document.borrow(), Document::Converted(..)) {
            return;
        }
        let Document::Converted(name, data) = self.document.replace(Document::Sent) else {
            return;
        };
        let Some(child) = self.frame.content_window() else {
            return;
        };
        let init = json!({"command":"init","data":{"config":{"lang":self.locale,"mode":"view","user":{"id":"viewer","name":"Zentrale"},"customization":{"compactToolbar":false,"hideRightMenu":false,"plugins":false,"macros":false,"chat":false}}}});
        let open = json!({"command":"openDocument","data":{"doc":{"title":name,"fileType":extension(&name),"key":"local-preview","permissions":{"edit":false,"print":false,"download":false,"comment":false}}}});
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            if display(child, data, &init.to_string(), &open.to_string())
                .await
                .is_err()
                && let Some(s) = weak.upgrade()
            {
                s.finish("error")
            }
        });
    }
}
