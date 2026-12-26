//! The renderer on Direct3D 11 in hidden windows: as the client asks for
//! it, then as Direct3D 11.0 alone (the floor switch). Every pipeline is
//! made, the debug layer (where Windows has it installed) reports no error,
//! and a frame of UI quads over a terrain face reads back as Vulkan's does.
//! So it does drawn order-independently and through a resource pack's post
//! chain.
//! Without a driver for an API: that part is skipped.

#![cfg(windows)]

#[path = "../../melon-render/tests/frame/mod.rs"]
mod frame;

#[path = "../../melon-render/tests/frame/chain.rs"]
mod chain;

#[path = "../../melon-render/tests/frame/direct3d.rs"]
mod direct3d;

use std::path::Path;

use direct3d::Way;
use frame::How;
use melon_render_dx11::DxPlatform;

/// None expanded or culled on the GPU: there is no multi-draw.
fn ways<'a>(how: How<'a>, chain: &'a Path) -> Vec<Way<'a>> {
    let oit = How { oit: true, ..how };
    let post = How {
        post: Some(chain),
        ..how
    };
    vec![
        ("draws", how, false),
        ("order-independent", oit, false),
        ("a post chain", post, false),
    ]
}

fn main() {
    direct3d::main::<DxPlatform>("Direct3D 11", ways);
}
