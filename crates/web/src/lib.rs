#[cfg(target_arch = "wasm32")]
mod appearance;
#[cfg(any(target_arch = "wasm32", test))]
mod audit;
#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(any(target_arch = "wasm32", test))]
mod composer;
#[cfg(any(target_arch = "wasm32", test))]
mod conversation;
#[cfg(target_arch = "wasm32")]
mod forms;
#[cfg(any(target_arch = "wasm32", test))]
mod gaeb;
#[cfg(target_arch = "wasm32")]
mod office;
#[cfg(any(target_arch = "wasm32", test))]
mod outbox;
#[cfg(any(target_arch = "wasm32", test))]
mod preview;
#[cfg(any(target_arch = "wasm32", test))]
use zentrale_transcript::markdown;
#[cfg(any(target_arch = "wasm32", test))]
mod private;
#[cfg(any(target_arch = "wasm32", test))]
mod settings_route;
#[cfg(any(target_arch = "wasm32", test))]
mod side;
#[cfg(any(target_arch = "wasm32", test))]
mod terminal;
#[cfg(any(target_arch = "wasm32", test))]
mod translation;
#[cfg(any(target_arch = "wasm32", test))]
mod usage;
#[cfg(target_arch = "wasm32")]
mod watch;
#[cfg(target_arch = "wasm32")]
mod workspace;
