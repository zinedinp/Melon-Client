//! Zip mods' WASM client modules (mod API 0.3, `wit/client/`): the runtime
//! on a thread of its own, the host side of every interface, and the panels
//! modules show beside menus. The render thread never waits on a module.

mod bindings;
mod client;
mod host;
pub mod panel;
mod runtime;
mod shared;
#[cfg(test)]
mod wit_copy;

pub use client::{ClientMods, ClientState, Menu};
pub use panel::draw::{EntityRequest, PanelDraw};
pub use panel::input::{MouseButton, PanelNode, PanelPart};
pub use panel::textures::PanelTextures;
pub use shared::Action;
