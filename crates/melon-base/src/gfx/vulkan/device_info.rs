//! What F3 shows about the GPU, from what numerobis read of it.

use majestix_vk::Gpu;
use numerobis::vulkan::DeviceType;

use crate::gfx::DeviceInfo;

/// `gpu`'s facts mapped onto the fields blaze3d's `GpuDevice` reports.
#[must_use]
pub fn read_device_info(gpu: &Gpu) -> DeviceInfo {
    let props = &gpu.properties;
    let info = gpu.info();
    let name = info.map_or_else(String::new, |i| i.name.clone());
    let type_suffix = match info.map(|i| i.device_type) {
        Some(DeviceType::IntegratedGpu) => " (iGPU)",
        Some(DeviceType::DiscreteGpu) => " (dGPU)",
        Some(DeviceType::VirtualGpu) => " (vGPU)",
        Some(DeviceType::Cpu) => " (software)",
        _ => "",
    };
    let pci = numerobis::pci::Gpu::from_pci(props.vendor_id, props.device_id).or_named(&name);
    let vendor = pci
        .vendor
        .name()
        .map_or_else(|| format!("0x{:04X}", props.vendor_id), str::to_owned);
    let unpack = |v: u32| format!("{}.{}.{}", (v >> 22) & 0x7F, (v >> 12) & 0x3FF, v & 0xFFF);
    // Mesa's info already starts with "Mesa"; NVIDIA's is just the version.
    let driver_detail = info.map_or_else(String::new, |i| {
        [i.driver_name.as_deref(), i.driver_info.as_deref()]
            .into_iter()
            .flatten()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    });
    DeviceInfo {
        driver_detail,
        name,
        type_suffix,
        vendor,
        backend: format!("Vulkan {}", unpack(props.api_version)),
        driver: numerobis::pci::driver_version(
            pci.vendor,
            props.driver_version,
            numerobis::pci::DriverOs::host(),
        )
        .to_string(),
        gpu: pci,
    }
}

#[cfg(test)]
mod tests {
    /// Prints what the log would say about each GPU; passes without Vulkan too.
    #[test]
    fn reads_the_driver() {
        let Ok(instance) = majestix_vk::Instance::new(majestix_vk::InstanceDesc::default()) else {
            return;
        };
        for gpu in instance.gpus(&[], &[], None).unwrap_or_default() {
            let info = super::read_device_info(&gpu);
            println!(
                "{}{} | {} | {} | {} | {}",
                info.name,
                info.type_suffix,
                info.vendor,
                info.backend,
                info.driver,
                info.driver_detail
            );
        }
    }
}
