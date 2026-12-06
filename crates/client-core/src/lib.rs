pub mod cache;
pub mod client;
pub mod ffi;

pub use cache::LocalCache;
pub use client::{AltingClient, ClientError, WsConnection};

uniffi::setup_scaffolding!();
