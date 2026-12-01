//! The formats packs name for their buffers (`colortex1Format = RGB16F`)
//! as Vulkan's. Where the device can't draw into or sample one (three
//! channels, `R11F_G11F_B10F` on some), the nearest it can: of the same
//! kind with as many channels and bits or more, then float.

use ash::vk;

/// What a format's texels are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Numeric {
    Unorm,
    Snorm,
    Float,
    Uint,
    Sint,
}

impl Numeric {
    /// Read as integers (`usampler2D`, `isampler2D`).
    pub(crate) fn integer(self) -> bool {
        matches!(self, Self::Uint | Self::Sint)
    }
}

struct Entry {
    name: &'static str,
    format: vk::Format,
    numeric: Numeric,
    /// Of the widest channel.
    bits: u8,
    channels: u8,
}

const fn e(
    name: &'static str,
    format: vk::Format,
    numeric: Numeric,
    bits: u8,
    channels: u8,
) -> Entry {
    Entry {
        name,
        format,
        numeric,
        bits,
        channels,
    }
}

use Numeric::{Float, Sint, Snorm, Uint, Unorm};
use vk::Format as F;

/// The names packs give (GL's internal formats).
const FORMATS: [Entry; 51] = [
    e("R8", F::R8_UNORM, Unorm, 8, 1),
    e("RG8", F::R8G8_UNORM, Unorm, 8, 2),
    e("RGB8", F::R8G8B8_UNORM, Unorm, 8, 3),
    e("RGBA8", F::R8G8B8A8_UNORM, Unorm, 8, 4),
    e("R8_SNORM", F::R8_SNORM, Snorm, 8, 1),
    e("RG8_SNORM", F::R8G8_SNORM, Snorm, 8, 2),
    e("RGB8_SNORM", F::R8G8B8_SNORM, Snorm, 8, 3),
    e("RGBA8_SNORM", F::R8G8B8A8_SNORM, Snorm, 8, 4),
    e("R16", F::R16_UNORM, Unorm, 16, 1),
    e("RG16", F::R16G16_UNORM, Unorm, 16, 2),
    e("RGB16", F::R16G16B16_UNORM, Unorm, 16, 3),
    e("RGBA16", F::R16G16B16A16_UNORM, Unorm, 16, 4),
    e("R16_SNORM", F::R16_SNORM, Snorm, 16, 1),
    e("RG16_SNORM", F::R16G16_SNORM, Snorm, 16, 2),
    e("RGB16_SNORM", F::R16G16B16_SNORM, Snorm, 16, 3),
    e("RGBA16_SNORM", F::R16G16B16A16_SNORM, Snorm, 16, 4),
    e("R16F", F::R16_SFLOAT, Float, 16, 1),
    e("RG16F", F::R16G16_SFLOAT, Float, 16, 2),
    e("RGB16F", F::R16G16B16_SFLOAT, Float, 16, 3),
    e("RGBA16F", F::R16G16B16A16_SFLOAT, Float, 16, 4),
    e("R32F", F::R32_SFLOAT, Float, 32, 1),
    e("RG32F", F::R32G32_SFLOAT, Float, 32, 2),
    e("RGB32F", F::R32G32B32_SFLOAT, Float, 32, 3),
    e("RGBA32F", F::R32G32B32A32_SFLOAT, Float, 32, 4),
    e("R8I", F::R8_SINT, Sint, 8, 1),
    e("RG8I", F::R8G8_SINT, Sint, 8, 2),
    e("RGBA8I", F::R8G8B8A8_SINT, Sint, 8, 4),
    e("R8UI", F::R8_UINT, Uint, 8, 1),
    e("RG8UI", F::R8G8_UINT, Uint, 8, 2),
    e("RGBA8UI", F::R8G8B8A8_UINT, Uint, 8, 4),
    e("R16I", F::R16_SINT, Sint, 16, 1),
    e("RG16I", F::R16G16_SINT, Sint, 16, 2),
    e("RGBA16I", F::R16G16B16A16_SINT, Sint, 16, 4),
    e("R16UI", F::R16_UINT, Uint, 16, 1),
    e("RG16UI", F::R16G16_UINT, Uint, 16, 2),
    e("RGBA16UI", F::R16G16B16A16_UINT, Uint, 16, 4),
    e("R32I", F::R32_SINT, Sint, 32, 1),
    e("RG32I", F::R32G32_SINT, Sint, 32, 2),
    e("RGB32I", F::R32G32B32_SINT, Sint, 32, 3),
    e("RGBA32I", F::R32G32B32A32_SINT, Sint, 32, 4),
    e("R32UI", F::R32_UINT, Uint, 32, 1),
    e("RG32UI", F::R32G32_UINT, Uint, 32, 2),
    e("RGB32UI", F::R32G32B32_UINT, Uint, 32, 3),
    e("RGBA32UI", F::R32G32B32A32_UINT, Uint, 32, 4),
    // Packed: no Vulkan format has GL's 3-3-2 or 4-4-4-4 at the same
    // place on every device, these do or fall back.
    e("R3_G3_B2", F::R8G8B8A8_UNORM, Unorm, 3, 3),
    e("RGB5_A1", F::A1R5G5B5_UNORM_PACK16, Unorm, 5, 4),
    e("RGBA4", F::R4G4B4A4_UNORM_PACK16, Unorm, 4, 4),
    e("RGB10_A2", F::A2B10G10R10_UNORM_PACK32, Unorm, 10, 4),
    e("RGB10_A2UI", F::A2B10G10R10_UINT_PACK32, Uint, 10, 4),
    e("R11F_G11F_B10F", F::B10G11R11_UFLOAT_PACK32, Float, 11, 3),
    e("RGB9_E5", F::E5B9G9R9_UFLOAT_PACK32, Float, 9, 3),
];

/// What a buffer's format must allow.
pub(crate) fn needs(mipmapped: bool) -> vk::FormatFeatureFlags {
    let mut needs =
        vk::FormatFeatureFlags::COLOR_ATTACHMENT | vk::FormatFeatureFlags::SAMPLED_IMAGE;
    if mipmapped {
        needs |= vk::FormatFeatureFlags::BLIT_SRC
            | vk::FormatFeatureFlags::BLIT_DST
            | vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR;
    }
    needs
}

/// The format for the name `name`, the first of its candidates
/// `supported` allows, and what its texels are.
pub(crate) fn pick(
    name: &str,
    supported: impl Fn(vk::Format) -> bool,
) -> anyhow::Result<(vk::Format, Numeric)> {
    let wanted = FORMATS
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| anyhow::anyhow!("unknown buffer format {name}"))?;
    candidates(wanted)
        .find(|e| supported(e.format))
        .map(|e| (e.format, e.numeric))
        .ok_or_else(|| anyhow::anyhow!("no format the device can draw into for {name}"))
}

/// `wanted`, then the formats of its kind with as many channels and bits
/// or more, fewest first; for normalized ones then the float formats.
fn candidates(wanted: &'static Entry) -> impl Iterator<Item = &'static Entry> {
    let wider = |numeric: Numeric, bits: u8| {
        let mut wider: Vec<&Entry> = FORMATS
            .iter()
            .filter(|e| e.numeric == numeric && e.channels >= wanted.channels && e.bits >= bits)
            .filter(|e| !std::ptr::eq(*e, wanted))
            .collect();
        wider.sort_by_key(|e| (e.bits, e.channels));
        wider
    };
    let mut all = vec![wanted];
    all.extend(wider(wanted.numeric, wanted.bits));
    if matches!(wanted.numeric, Unorm | Snorm) {
        all.extend(wider(Float, wanted.bits.max(16)));
    }
    all.into_iter()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_when_supported() {
        assert_eq!(
            pick("RGBA16F", |_| true).unwrap(),
            (F::R16G16B16A16_SFLOAT, Float)
        );
        assert_eq!(pick("rgb8", |_| true).unwrap().0, F::R8G8B8_UNORM);
    }

    #[test]
    fn three_channels_become_four_then_wider() {
        let four = |f: vk::Format| f != F::R8G8B8_UNORM;
        assert_eq!(pick("RGB8", four).unwrap().0, F::R8G8B8A8_UNORM);
        let packed = |f| !matches!(f, F::B10G11R11_UFLOAT_PACK32 | F::R16G16B16_SFLOAT);
        assert_eq!(
            pick("R11F_G11F_B10F", packed).unwrap(),
            (F::R16G16B16A16_SFLOAT, Float)
        );
        let one_unorm16 = |f| f == F::R16G16B16A16_UNORM || f == F::R16_SFLOAT;
        assert_eq!(
            pick("R16", one_unorm16).unwrap().0,
            F::R16G16B16A16_UNORM,
            "normalized as asked, before float"
        );
        let no_unorm16 = |f| f == F::R16_SFLOAT;
        assert_eq!(pick("R16", no_unorm16).unwrap().0, F::R16_SFLOAT);
        let ints = |f| f == F::R32G32B32A32_UINT;
        assert_eq!(pick("R8UI", ints).unwrap(), (F::R32G32B32A32_UINT, Uint));
    }

    #[test]
    fn unknown_or_impossible_fails() {
        assert!(pick("RGBA7", |_| true).is_err());
        assert!(pick("RGBA8", |_| false).is_err());
    }
}
