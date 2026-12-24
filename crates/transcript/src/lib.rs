#[cfg(target_arch = "wasm32")]
pub mod dom;
pub mod markdown;
pub mod markup;
#[cfg(all(feature = "offline", target_arch = "wasm32"))]
mod offline;
#[cfg(any(test, target_arch = "wasm32"))]
mod patch;
