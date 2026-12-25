#[cfg(target_arch = "wasm32")]
mod appearance;
#[cfg(any(target_arch = "wasm32", test))]
mod audit;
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
mod side;
#[cfg(any(target_arch = "wasm32", test))]
mod terminal;
#[cfg(any(target_arch = "wasm32", test))]
mod translation;
#[cfg(target_arch = "wasm32")]
mod watch;
#[cfg(target_arch = "wasm32")]
mod workspace;
#[cfg(any(target_arch = "wasm32", test))]
mod workspace_link;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn tool_details(data: &str, english: bool, diagnostics: bool) -> String {
    use zentrale_transcript::activity::View;
    let Ok(data) = serde_json::from_str(data) else {
        return "[]".into();
    };
    let parts = View {
        english,
        diagnostics,
    }
    .parts(&data);
    serde_json::to_string(&parts).unwrap_or_else(|_| "[]".into())
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn markup(source: &str, math: bool, line: usize) -> String {
    serde_json::to_string(&zentrale_transcript::markup::tokens(source, math, line)).unwrap()
}
