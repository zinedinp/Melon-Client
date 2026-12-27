//! What the Melon client and the Melon launcher share. Nothing here knows the game.

pub mod auth;
pub mod diagnose;
#[cfg(feature = "vulkan")]
pub mod display;
pub mod folders;
pub mod gfx;
#[cfg(feature = "glyphs")]
pub mod glyphs;
pub mod heap;
pub mod home;
pub mod i18n;
pub mod json_file;
pub mod platform;
pub mod prepare;
pub mod shaderpack;
pub mod sysinfo;
pub mod util;

/// Held by each test that changes environment variables: tests run in parallel.
#[cfg(test)]
pub(crate) static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
