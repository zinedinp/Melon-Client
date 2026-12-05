//! Which GPU renders: numerobis's ranking (discrete before integrated,
//! layered and software drivers last, then more VRAM), unless the GPU
//! switch (`--gpu`, `MELON_GPU`) names one by index or name.

use majestix_vk::Gpu;
use numerobis::vulkan::rank;

/// The index into `gpus` to render with.
///
/// # Errors
///
/// When no GPU can draw (and present, where a surface was asked about).
pub fn pick(gpus: &[Gpu]) -> anyhow::Result<usize> {
    let name = |g: &Gpu| g.info().map_or_else(|| "?".to_owned(), |i| i.name.clone());
    for (i, gpu) in gpus.iter().enumerate() {
        match gpu.info() {
            Some(info) if gpu.usable() => crate::info!(
                "vulkan: GPU {i}: {} ({:?}, {} MiB)",
                info.name,
                info.device_type,
                gpu.plan.memory().map_or(0, |m| m.vram() >> 20)
            ),
            _ => crate::warn!("vulkan: {} unusable (no present or swapchain)", name(gpu)),
        }
    }
    let usable: Vec<usize> = (0..gpus.len()).filter(|&i| gpus[i].usable()).collect();
    let names: Vec<String> = usable.iter().map(|&i| name(&gpus[i])).collect();
    let forced = crate::gfx::switches::get().gpu.and_then(|setting| {
        let found = forced(&names, &setting);
        if found.is_none() {
            crate::warn!("vulkan: GPU {setting} matches none, choosing one");
        }
        found
    });
    let plans: Vec<_> = usable.iter().map(|&i| gpus[i].plan.clone()).collect();
    let choice = forced
        .or_else(|| rank(&plans, &[]).first().copied())
        .map(|at| usable[at])
        .ok_or_else(|| anyhow::anyhow!("no usable Vulkan GPU found"))?;
    crate::info!("vulkan: using GPU {choice}: {}", name(&gpus[choice]));
    Ok(choice)
}

/// The GPU switch: an index into `names`, or a part of one.
fn forced(names: &[String], setting: &str) -> Option<usize> {
    let setting = setting.trim();
    if let Ok(index) = setting.parse::<usize>() {
        return (index < names.len()).then_some(index);
    }
    let needle = setting.to_ascii_lowercase();
    names
        .iter()
        .position(|n| n.to_ascii_lowercase().contains(&needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forced_by_index_or_name() {
        let names = ["Intel UHD 770".to_owned(), "Intel Arc B580".to_owned()];
        assert_eq!(forced(&names, "0"), Some(0));
        assert_eq!(forced(&names, "arc"), Some(1));
        assert_eq!(forced(&names, "7"), None);
        assert_eq!(forced(&names, "radeon"), None);
    }
}
