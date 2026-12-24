#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(any(target_arch = "wasm32", test))]
mod conversation;
#[cfg(target_arch = "wasm32")]
mod forms;
#[cfg(any(target_arch = "wasm32", test))]
use zentrale_transcript::markdown;
#[cfg(any(target_arch = "wasm32", test))]
mod private;
#[cfg(any(target_arch = "wasm32", test))]
mod terminal;
#[cfg(target_arch = "wasm32")]
mod workspace;
