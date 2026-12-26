//! The HDR output pass and the frame statistics on Direct3D 11, with the
//! debug layer.

#![cfg(windows)]

#[path = "../../melon-render/tests/hdr/mod.rs"]
mod hdr;

use majestix_dx11::{Device, Direct3D11, Frames};
use melon_base::gfx::directx::{debug_errors, dx11};
use melon_render::Platform as _;
use melon_render_dx11::DxPlatform;

/// `test` on a device with the debug layer and one frame, no error left.
fn on_the_device(test: impl FnOnce(&Device, &mut Frames)) {
    let made = dx11::create(true).expect("a Direct3D 11 device");
    let mut frames = Frames::new(&made.device, 1).expect("frames");
    test(&made.device, &mut frames);
    drop(frames);
    dx11::log_messages(&made.device);
    assert_eq!(debug_errors(), 0, "errors of the debug layer");
}

#[test]
fn the_output_pass_codes_as_keinbonus_does() {
    on_the_device(|device, frames| {
        let code = DxPlatform::shader;
        let checked =
            hdr::the_output_pass_codes_as_keinbonus_does::<Direct3D11>(device, frames, code);
        // DXGI has no `A2R10G10B10`, FreeSync 2's on Vulkan.
        assert_eq!(checked, 15, "every other output has a format");
    });
}

#[cfg(feature = "hdr")]
#[test]
fn the_frame_statistics_count_the_scene_image() {
    on_the_device(|device, frames| {
        let code = DxPlatform::shader;
        hdr::the_frame_statistics_count_the_scene_image::<Direct3D11>(device, frames, code);
    });
}
