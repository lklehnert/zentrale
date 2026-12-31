//! Keep the image only as long as its chat element is mounted.
use super::*;
use gpui_kit::{Corners, Entity, IntoElement, RenderImage, RenderOnce, canvas};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use web_sys::js_sys::{Array, Uint8Array};

#[derive(IntoElement)]
pub(super) struct Picture {
    pub source: Rc<str>,
    pub description: Rc<str>,
}

#[derive(Clone, Copy, Hash, PartialEq)]
#[repr(u32)]
pub(super) enum Mode {
    Diagram = 0,
    Inline = 1,
    Display = 2,
}

#[derive(Clone)]
pub(super) struct Raster {
    pub image: Arc<RenderImage>,
    pub width: f32,
    pub height: f32,
    pub baseline: f32,
}

pub(super) enum State {
    Pending,
    Ready(Raster),
    Failed,
}

async fn rasterize(source: &str, mode: Mode, ink: u32) -> Option<State> {
    let result = raster(source, mode as u32).await.ok()?;
    let width = result.get(0).as_f64()? as u32;
    let height = result.get(1).as_f64()? as u32;
    let baseline = result.get(3).as_f64()? as f32;
    if !(1..=1728).contains(&width) || !(1..=1088).contains(&height) || !baseline.is_finite() {
        return None;
    }
    let mut bytes = result.get(2).dyn_into::<Uint8Array>().ok()?.to_vec();
    if mode != Mode::Diagram {
        // Use the glyph mask with the active theme's ink on any chat background.
        for pixel in bytes.as_chunks_mut::<4>().0 {
            pixel[..3].copy_from_slice(&ink.to_le_bytes()[..3]);
        }
    }
    let buffer = image::RgbaImage::from_raw(width, height, bytes)?;
    let image = RenderImage::new([image::Frame::new(buffer)]);
    Some(State::Ready(Raster {
        image: Arc::new(image),
        width: width as f32 / 2.,
        height: height as f32 / 2.,
        baseline,
    }))
}

pub(super) fn load(
    source: Rc<str>,
    mode: Mode,
    window: &mut Window,
    cx: &mut App,
) -> Entity<State> {
    let ink = crate::appearance::current().color(INK);
    let mut hash = DefaultHasher::new();
    (&source, mode, ink).hash(&mut hash);
    window.use_keyed_state(("typeset", hash.finish()), cx, |_, cx| {
        cx.spawn(async move |entity, cx| {
            let rendered = rasterize(&source, mode, ink).await.unwrap_or(State::Failed);
            let _ = entity.update(cx, |state, cx| {
                *state = rendered;
                cx.notify();
            });
        })
        .detach();
        State::Pending
    })
}

impl RenderOnce for Picture {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = load(self.source, Mode::Diagram, window, cx);
        let panel = div().w_full().min_w_0().flex().flex_col().items_center();
        match state.read(cx) {
            State::Ready(raster) => {
                let image = raster.image.clone();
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
                .aspect_ratio(raster.width / raster.height);
                panel.child(
                    div()
                        .w_full()
                        .max_w(px(raster.width + 24.))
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
let worker, idle;
function closeWorker() {
    worker?.terminate();
    worker = undefined;
}
async function draw(source, mode) {
    assets ??= globalThis.zentraleTikz().catch(error => {
        assets = undefined;
        throw error;
    });
    const { url, module } = await assets;
    clearTimeout(idle);
    worker ??= new Worker(url);
    let timer;
    try {
        const result = await new Promise((resolve, reject) => {
            timer = setTimeout(reject, 5000);
            worker.onerror = event => { event.preventDefault(); reject(); };
            worker.onmessageerror = reject;
            worker.onmessage = event => resolve(event.data);
            worker.postMessage({ module, source, mode });
        });
        idle = setTimeout(closeWorker, 500);
        return result;
    } catch (error) {
        closeWorker();
        throw error;
    } finally {
        clearTimeout(timer);
    }
}
export function raster(source, mode) {
    const job = queue.then(() => draw(source, mode));
    queue = job.then(() => {}, () => {});
    return job;
}
"#)]
extern "C" {
    #[wasm_bindgen(catch)]
    async fn raster(source: &str, mode: u32) -> Result<Array, JsValue>;
}
