//! What the renderers' headless Vulkan tests share: an instance with
//! validation logging into one list, the game's GPU, and checks on the log.

use super::{api, device, features};
use ash::vk;
use numerobis::vulkan::ApiVersion;
use std::path::PathBuf;
use std::sync::Mutex;

static MESSAGES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Held by each test on the device for its whole run: [`messages`] is one
/// log for all of them.
static SERIAL: Mutex<()> = Mutex::new(());

/// The device's tests one at a time.
pub fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What the validation layer logged.
pub fn messages() -> std::sync::MutexGuard<'static, Vec<String>> {
    MESSAGES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn local_layer_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.vulkan/validation")
}

fn ensure_layer_search_path() {
    if std::env::var_os("VK_LAYER_PATH").is_some() {
        return;
    }
    let dir = local_layer_dir();
    if dir.join("VkLayer_khronos_validation.json").is_file() {
        // SAFETY: test-only, before the first Vulkan instance; on Unix another test reading the environment then could race (Windows serializes it).
        unsafe {
            std::env::set_var("VK_LAYER_PATH", dir);
        }
    }
}

/// An instance asking for at most `ceiling`, with validation and its
/// synchronization checks logging into [`messages`].
///
/// # Errors
///
/// Without the Khronos validation layer, or when Vulkan doesn't load.
pub fn validated_instance(ceiling: ApiVersion) -> anyhow::Result<majestix_vk::Instance> {
    ensure_layer_search_path();
    super::loader::prepare();
    let instance = majestix_vk::Instance::new(majestix_vk::InstanceDesc {
        app: c"Melon",
        ceiling,
        validation: true,
        sync_validation: true,
        on_message: Some(Box::new(|_, text| messages().push(text.to_owned()))),
        ..majestix_vk::InstanceDesc::default()
    })?;
    anyhow::ensure!(
        instance.validated(),
        "VK_LAYER_KHRONOS_validation missing. Install vulkan-validation-layers, \
         or put the Khronos layer in .vulkan/validation (VkLayer_khronos_validation.json), \
         or set VK_LAYER_PATH. See https://github.com/KhronosGroup/Vulkan-ValidationLayers"
    );
    Ok(instance)
}

/// The GPU the game picks, with the game's features, so the layer checks
/// the chain it builds.
pub struct Gpu {
    pub instance: majestix_vk::Instance,
    pub gpu: device::Gpu,
}

impl Gpu {
    /// At the version the game picks.
    ///
    /// # Errors
    ///
    /// As [`Self::at`].
    pub fn new() -> anyhow::Result<Self> {
        Self::at(None)
    }

    /// At `version` instead, if given: `1.0` checks the floor every path has.
    ///
    /// # Errors
    ///
    /// Without validation, or when no GPU fits.
    pub fn at(version: Option<ApiVersion>) -> anyhow::Result<Self> {
        let instance = validated_instance(version.unwrap_or_else(api::ceiling))?;
        let gpu = device::pick(&instance, None, features::GAME)?;
        Ok(Self { instance, gpu })
    }

    /// majestix-vk's device and its queue; the device keeps the instance alive.
    ///
    /// # Errors
    ///
    /// When the device can't be made.
    pub fn device(&self) -> anyhow::Result<(majestix_vk::Device, majestix_vk::Queue)> {
        device::create(&self.instance, &self.gpu)
    }
}

/// Fails the test on anything the validation layer logged.
///
/// # Panics
///
/// On a message.
pub fn assert_clean() {
    let messages = messages();
    assert!(
        messages.is_empty(),
        "Vulkan validation:\n{}",
        messages.join("\n")
    );
}

/// Fails on what the layer logged since the last check at `stage`, and forgets it.
///
/// # Panics
///
/// On a message.
pub fn assert_clean_at(stage: &str) {
    let mut messages = messages();
    let found = std::mem::take(&mut *messages);
    drop(messages);
    assert!(
        found.is_empty(),
        "Vulkan validation ({stage}):\n{}",
        found.join("\n")
    );
}

/// Makes what `src` wrote visible to the host.
pub fn host_read(rec: &mut majestix_vk::Recording<'_>, src: majestix_vk::Scope) {
    rec.barrier(&majestix_vk::Barriers {
        memory: &[majestix_vk::MemoryBarrier {
            src,
            dst: majestix_vk::Scope::new(
                vk::PipelineStageFlags2::HOST,
                vk::AccessFlags2::HOST_READ,
            ),
        }],
        ..majestix_vk::Barriers::default()
    });
}

/// Clears each image to its colour from whatever it held, then hands them
/// all to `reader` in `layout`.
pub fn clear_images(
    rec: &mut majestix_vk::Recording<'_>,
    images: &[(majestix_vk::Image, [f32; 4])],
    (reader, layout): (majestix_vk::Scope, vk::ImageLayout),
) {
    use majestix_vk::{Barriers, ImageBarrier, Scope};
    let written = Scope::new(
        vk::PipelineStageFlags2::CLEAR,
        vk::AccessFlags2::TRANSFER_WRITE,
    );
    let dst = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
    let to_clear: Vec<ImageBarrier> = images
        .iter()
        .map(|&(image, _)| {
            ImageBarrier::whole(image, Scope::NONE, written, vk::ImageLayout::UNDEFINED, dst)
        })
        .collect();
    rec.barrier(&Barriers {
        images: &to_clear,
        ..Barriers::default()
    });
    for &(image, color) in images {
        rec.clear_color_image(
            image,
            dst,
            vk::ClearColorValue { float32: color },
            &[image.whole()],
        );
    }
    let cleared: Vec<ImageBarrier> = images
        .iter()
        .map(|&(image, _)| ImageBarrier::whole(image, written, reader, dst, layout))
        .collect();
    rec.barrier(&Barriers {
        images: &cleared,
        ..Barriers::default()
    });
}
