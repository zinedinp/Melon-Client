//! The GPU Melon draws with and its device, through majestix-vk's bring-up
//! with Melon's choices: the [`features`](super::features) it wants and
//! [`device_pick`](super::device_pick)'s rule.

use majestix_vk::{Instance, Surface};
use numerobis::vulkan::Capability;

use crate::gfx::DeviceInfo;
use crate::gfx::vulkan::features::{self, Features};
use crate::gfx::vulkan::read_device_info;

/// The picked GPU and what Melon reads of it once.
pub struct Gpu {
    pub gpu: majestix_vk::Gpu,
    /// The one family Melon draws, computes and presents with.
    pub queue_family: u32,
    pub timestamp_bits: u32,
    pub info: DeviceInfo,
    pub features: Features,
}

/// The GPU [`device_pick`](super::device_pick) chooses (one that presents
/// to `surface`, where given), probed for `wanted` less what the
/// `MELON_NO_*` switches turn off.
///
/// # Errors
///
/// When the GPUs can't be listed or none can draw (to `surface`).
pub fn pick(
    instance: &Instance,
    surface: Option<&Surface>,
    wanted: &[Capability],
) -> anyhow::Result<Gpu> {
    let wanted = features::wanted(wanted);
    let mut gpus = instance.gpus(&wanted, &[], surface)?;
    let at = super::device_pick::pick(&gpus)?;
    let gpu = gpus.swap_remove(at);
    crate::info!("vulkan: {}", gpu.plan);
    let queue_family = gpu
        .family
        .ok_or_else(|| anyhow::anyhow!("the picked GPU has no family to draw with"))?;
    Ok(Gpu {
        queue_family,
        timestamp_bits: gpu.timestamp_bits,
        info: read_device_info(&gpu),
        features: Features {
            plan: gpu.plan.clone(),
        },
        gpu,
    })
}

/// The device with the picked features on, and its one queue. Its memory
/// warnings go to the log; a heap past its budget reports
/// [`pressure`](crate::gfx::pressure).
///
/// # Errors
///
/// When `vkCreateDevice` fails.
pub fn create(
    instance: &Instance,
    gpu: &Gpu,
) -> anyhow::Result<(majestix_vk::Device, majestix_vk::Queue)> {
    let device = instance.create_device(&gpu.gpu, &[(gpu.queue_family, 1)])?;
    device.on_warning(|warning| {
        crate::warn!("gpu: {warning}");
        if matches!(warning, majestix_vk::Warning::OverBudget { .. }) {
            crate::gfx::pressure::report();
        }
    });
    let queue = device.queue(gpu.queue_family, 0)?;
    Ok((device, queue))
}
