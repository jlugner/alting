pub mod cache;
pub mod client;
pub mod directory;
pub mod ffi;

pub use cache::LocalCache;
pub use client::{AltingClient, ClientError, WsConnection};
pub use directory::{
    follow_up_welcome, welcome_follow_up, DirectorySnapshot, WelcomeFollowUp,
};

uniffi::setup_scaffolding!();
