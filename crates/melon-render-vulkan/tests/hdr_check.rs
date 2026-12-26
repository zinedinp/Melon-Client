//! The HDR output pass and the frame statistics on Vulkan, validated.

#[path = "../../melon-render/tests/hdr/mod.rs"]
mod hdr;

use majestix_vk::{Device, Frames, Vulkan};
use melon_base::gfx::vulkan::check::{Gpu, assert_clean, messages, serial};
use melon_render::Platform as _;
use melon_render_vulkan::VulkanPlatform;

/// `test` on a validated device with one frame, no message left.
fn on_the_device(test: impl FnOnce(&Device, &mut Frames)) {
    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (device, queue) = gpu.device().expect("majestix-vk device");
    let mut frames = Frames::new(&device, &queue, 1).expect("frames");
    test(&device, &mut frames);
    drop(frames);
    drop(queue);
    drop(device);
    assert_clean();
}

#[test]
fn the_output_pass_codes_as_keinbonus_does() {
    on_the_device(|device, frames| {
        let code = VulkanPlatform::shader;
        let checked = hdr::the_output_pass_codes_as_keinbonus_does::<Vulkan>(device, frames, code);
        assert_eq!(checked, 16, "every output has a format");
    });
}

#[cfg(feature = "hdr")]
#[test]
fn the_frame_statistics_count_the_scene_image() {
    on_the_device(|device, frames| {
        let code = VulkanPlatform::shader;
        hdr::the_frame_statistics_count_the_scene_image::<Vulkan>(device, frames, code);
    });
}
