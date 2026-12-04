//! What F3 shows about the GPU, from what numerobis read of it.

use majestix_vk::Gpu;
use numerobis::vulkan::DeviceType;

use crate::gfx::DeviceInfo;

/// `gpu`'s facts mapped onto the fields blaze3d's `GpuDevice` reports.
#[must_use]
pub fn read_device_info(gpu: &Gpu) -> DeviceInfo {
    let Some(info) = gpu.info() else {
        return DeviceInfo {
            driver_detail: String::new(),
            name: String::new(),
            type_suffix: "",
            vendor: String::new(),
            backend: "Vulkan".to_owned(),
            driver: String::new(),
            gpu: numerobis::pci::Gpu::from_pci(0, 0),
        };
    };
    let type_suffix = match info.device_type {
        DeviceType::IntegratedGpu => " (iGPU)",
        DeviceType::DiscreteGpu => " (dGPU)",
        DeviceType::VirtualGpu => " (vGPU)",
        DeviceType::Cpu => " (software)",
        DeviceType::Other => "",
    };
    let pci = info.gpu();
    let vendor = pci
        .vendor
        .name()
        .map_or_else(|| format!("0x{:04X}", info.vendor_id), str::to_owned);
    // Mesa's info already starts with "Mesa"; NVIDIA's is just the version.
    let driver_detail = [info.driver_name.as_deref(), info.driver_info.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let backend = info.api.map_or_else(
        || "Vulkan".to_owned(),
        |v| format!("Vulkan {}.{}.{}", v.major, v.minor, v.patch),
    );
    DeviceInfo {
        driver_detail,
        name: info.name.clone(),
        type_suffix,
        vendor,
        backend,
        driver: numerobis::pci::driver_version(
            pci.vendor,
            info.driver_version,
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
