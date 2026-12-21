pub mod cache;
pub mod client;
pub mod ffi;
pub mod ws_reconnect;

pub use cache::LocalCache;
pub use client::{AltingClient, ClientError, WsConnection};
pub use ws_reconnect::{
    reconnect_delay, reconnect_delay_ms, reconnect_delay_ms_with_base, reconnect_delay_with_base,
    WS_RECONNECT_BASE_MS, WS_RECONNECT_CAP_MS, WS_RECONNECT_MAX_SHIFT,
};

uniffi::setup_scaffolding!();
