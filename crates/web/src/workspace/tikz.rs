//! Keep the image only as long as its chat element is mounted.
use super::*;
use gpui_kit::{Corners, IntoElement, RenderImage, RenderOnce, canvas};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use web_sys::js_sys::{Array, Uint8Array};

#[derive(IntoElement)]
pub(super) struct Picture {
    pub source: Rc<str>,
    pub description: Rc<str>,
}

enum State {
    Pending,
    Ready(Arc<RenderImage>, f32, f32),
    Failed,
}

async fn rasterize(source: &str) -> Option<State> {
    let result = raster(source).await.ok()?;
    let width = result.get(0).as_f64()? as u32;
    let height = result.get(1).as_f64()? as u32;
    if !(1..=1728).contains(&width) || !(1..=1088).contains(&height) {
        return None;
    }
    let bytes = result.get(2).dyn_into::<Uint8Array>().ok()?.to_vec();
    let buffer = image::RgbaImage::from_raw(width, height, bytes)?;
    let image = RenderImage::new([image::Frame::new(buffer)]);
    Some(State::Ready(
        Arc::new(image),
        width as f32 / 2.,
        width as f32 / height as f32,
    ))
}

impl RenderOnce for Picture {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut hash = DefaultHasher::new();
        self.source.hash(&mut hash);
        let state = window.use_keyed_state(("tikz", hash.finish()), cx, |_, cx| {
            cx.spawn(async move |entity, cx| {
                let rendered = rasterize(&self.source).await.unwrap_or(State::Failed);
                let _ = entity.update(cx, |state, cx| {
                    *state = rendered;
                    cx.notify();
                });
            })
            .detach();
            State::Pending
        });
        let panel = div().w_full().min_w_0().flex().flex_col().items_center();
        match state.read(cx) {
            State::Ready(image, width, ratio) => {
                let image = image.clone();
                let graphic = canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        if window.content_mask().bounds.intersects(&bounds) {
                            let _ = window.paint_image(
                                bounds,
                                bounds,
                                Corners::default(),
                                image,
                                0,
                                false,
                            );
                        }
                    },
                )
                .w_full()
                .aspect_ratio(*ratio);
                panel.child(
                    div()
                        .w_full()
                        .max_w(px(width + 24.))
                        .p_3()
                        .rounded_lg()
                        .bg(gpui_kit::white())
                        .child(graphic),
                )
            }
            State::Pending => panel
                .py_4()
                .text_sm()
                .text_color(color(MUTED))
                .child(tr("Diagramm wird gezeichnet …")),
            State::Failed => panel
                .py_2()
                .text_sm()
                .text_color(color(MUTED))
                .child(tr("TikZ-Diagramm konnte nicht gezeichnet werden."))
                .child(self.description.to_string()),
        }
    }
}

#[wasm_bindgen(inline_js = r#"
let assets;
let queue = Promise.resolve();
async function draw(source) {
    assets ??= globalThis.zentraleTikz().catch(error => {
        assets = undefined;
        throw error;
    });
    const { url, module } = await assets;
    const worker = new Worker(url);
    let timer;
    try {
        return await new Promise((resolve, reject) => {
            timer = setTimeout(reject, 5000);
            worker.onerror = event => { event.preventDefault(); reject(); };
            worker.onmessageerror = reject;
            worker.onmessage = event => resolve(event.data);
            worker.postMessage({ module, source });
        });
    } finally {
        clearTimeout(timer);
        worker.terminate();
    }
}
export function raster(source) {
    const job = queue.then(() => draw(source));
    queue = job.then(() => {}, () => {});
    return job;
}
"#)]
extern "C" {
    #[wasm_bindgen(catch)]
    async fn raster(source: &str) -> Result<Array, JsValue>;
}
