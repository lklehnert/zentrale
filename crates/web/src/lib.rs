#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(any(target_arch = "wasm32", test))]
mod conversation;
#[cfg(target_arch = "wasm32")]
mod forms;
#[cfg(any(target_arch = "wasm32", test))]
mod gaeb;
#[cfg(target_arch = "wasm32")]
mod office;
#[cfg(any(target_arch = "wasm32", test))]
use zentrale_transcript::markdown;
#[cfg(any(target_arch = "wasm32", test))]
mod private;
#[cfg(any(target_arch = "wasm32", test))]
mod terminal;
#[cfg(target_arch = "wasm32")]
mod watch;
#[cfg(target_arch = "wasm32")]
mod workspace;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn markup(source: &str, math: bool, line: usize) -> String {
    serde_json::to_string(&zentrale_transcript::markup::tokens(source, math, line)).unwrap()
}
