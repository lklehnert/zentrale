//! In-process application backend. Storage, timers and the network transport
//! are provided by the host while the remaining services are migrated.
pub mod access;
#[cfg(not(target_arch = "wasm32"))]
mod activity;
pub mod attachments;
#[cfg(not(target_arch = "wasm32"))]
mod catalog;
#[cfg(not(target_arch = "wasm32"))]
mod chat;
pub mod config;
#[cfg(not(target_arch = "wasm32"))]
mod conversations;
pub mod effort;
#[cfg(not(target_arch = "wasm32"))]
mod forge;
pub mod goal;
#[cfg(not(target_arch = "wasm32"))]
mod history;
#[cfg(not(target_arch = "wasm32"))]
mod hosted;
#[cfg(not(target_arch = "wasm32"))]
mod http;
#[cfg(not(target_arch = "wasm32"))]
mod humanizer;
#[cfg(not(target_arch = "wasm32"))]
mod import;
#[cfg(not(target_arch = "wasm32"))]
mod inference;
#[cfg(not(target_arch = "wasm32"))]
mod instructions;
#[cfg(not(target_arch = "wasm32"))]
mod mcp;
#[cfg(not(target_arch = "wasm32"))]
mod memory;
pub mod models;
#[cfg(not(target_arch = "wasm32"))]
mod outbound;
#[cfg(not(target_arch = "wasm32"))]
mod password;
pub mod provider;
pub mod receipt;
#[cfg(not(target_arch = "wasm32"))]
mod sandbox;
#[cfg(not(target_arch = "wasm32"))]
mod schedule;
#[cfg(not(target_arch = "wasm32"))]
mod seed;
#[cfg(not(target_arch = "wasm32"))]
mod session;
#[cfg(not(target_arch = "wasm32"))]
mod storage;
#[cfg(not(target_arch = "wasm32"))]
mod stream;
#[cfg(not(target_arch = "wasm32"))]
mod transport;
#[cfg(not(target_arch = "wasm32"))]
mod usage;
