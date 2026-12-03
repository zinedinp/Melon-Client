//! The formats packs name for their buffers (`colortex1Format = RGB16F`)
//! as majestix's. Where the device can't draw into or sample one (three
//! channels, `R11F_G11F_B10F` on some), the nearest it can: of the same
//! kind with as many channels and bits or more, then float.

use majestix_core::desc::Format;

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
    format: Format,
    numeric: Numeric,
    /// Of the widest channel.
    bits: u8,
    channels: u8,
}

const fn e(
    name: &'static str,
    format: Format,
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
use Format as F;

/// The names packs give (GL's internal formats).
const FORMATS: [Entry; 51] = [
    e("R8", F::R8Unorm, Unorm, 8, 1),
    e("RG8", F::Rg8Unorm, Unorm, 8, 2),
    e("RGB8", F::Rgb8Unorm, Unorm, 8, 3),
    e("RGBA8", F::Rgba8Unorm, Unorm, 8, 4),
    e("R8_SNORM", F::R8Snorm, Snorm, 8, 1),
    e("RG8_SNORM", F::Rg8Snorm, Snorm, 8, 2),
    e("RGB8_SNORM", F::Rgb8Snorm, Snorm, 8, 3),
    e("RGBA8_SNORM", F::Rgba8Snorm, Snorm, 8, 4),
    e("R16", F::R16Unorm, Unorm, 16, 1),
    e("RG16", F::Rg16Unorm, Unorm, 16, 2),
    e("RGB16", F::Rgb16Unorm, Unorm, 16, 3),
    e("RGBA16", F::Rgba16Unorm, Unorm, 16, 4),
    e("R16_SNORM", F::R16Snorm, Snorm, 16, 1),
    e("RG16_SNORM", F::Rg16Snorm, Snorm, 16, 2),
    e("RGB16_SNORM", F::Rgb16Snorm, Snorm, 16, 3),
    e("RGBA16_SNORM", F::Rgba16Snorm, Snorm, 16, 4),
    e("R16F", F::R16Sfloat, Float, 16, 1),
    e("RG16F", F::Rg16Sfloat, Float, 16, 2),
    e("RGB16F", F::Rgb16Sfloat, Float, 16, 3),
    e("RGBA16F", F::Rgba16Sfloat, Float, 16, 4),
    e("R32F", F::R32Sfloat, Float, 32, 1),
    e("RG32F", F::Rg32Sfloat, Float, 32, 2),
    e("RGB32F", F::Rgb32Sfloat, Float, 32, 3),
    e("RGBA32F", F::Rgba32Sfloat, Float, 32, 4),
    e("R8I", F::R8Sint, Sint, 8, 1),
    e("RG8I", F::Rg8Sint, Sint, 8, 2),
    e("RGBA8I", F::Rgba8Sint, Sint, 8, 4),
    e("R8UI", F::R8Uint, Uint, 8, 1),
    e("RG8UI", F::Rg8Uint, Uint, 8, 2),
    e("RGBA8UI", F::Rgba8Uint, Uint, 8, 4),
    e("R16I", F::R16Sint, Sint, 16, 1),
    e("RG16I", F::Rg16Sint, Sint, 16, 2),
    e("RGBA16I", F::Rgba16Sint, Sint, 16, 4),
    e("R16UI", F::R16Uint, Uint, 16, 1),
    e("RG16UI", F::Rg16Uint, Uint, 16, 2),
    e("RGBA16UI", F::Rgba16Uint, Uint, 16, 4),
    e("R32I", F::R32Sint, Sint, 32, 1),
    e("RG32I", F::Rg32Sint, Sint, 32, 2),
    e("RGB32I", F::Rgb32Sint, Sint, 32, 3),
    e("RGBA32I", F::Rgba32Sint, Sint, 32, 4),
    e("R32UI", F::R32Uint, Uint, 32, 1),
    e("RG32UI", F::Rg32Uint, Uint, 32, 2),
    e("RGB32UI", F::Rgb32Uint, Uint, 32, 3),
    e("RGBA32UI", F::Rgba32Uint, Uint, 32, 4),
    // Packed: no format has GL's 3-3-2 on every device; these do or fall
    // back.
    e("R3_G3_B2", F::Rgba8Unorm, Unorm, 3, 3),
    e("RGB5_A1", F::A1r5g5b5Unorm, Unorm, 5, 4),
    e("RGBA4", F::R4g4b4a4Unorm, Unorm, 4, 4),
    e("RGB10_A2", F::A2b10g10r10Unorm, Unorm, 10, 4),
    e("RGB10_A2UI", F::A2b10g10r10Uint, Uint, 10, 4),
    e("R11F_G11F_B10F", F::B10g11r11Ufloat, Float, 11, 3),
    e("RGB9_E5", F::E5b9g9r9Ufloat, Float, 9, 3),
];

/// The format for the name `name`, the first of its candidates
/// `supported` allows, and what its texels are.
pub(crate) fn pick(
    name: &str,
    supported: impl Fn(Format) -> bool,
) -> anyhow::Result<(Format, Numeric)> {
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
            (F::Rgba16Sfloat, Float)
        );
        assert_eq!(pick("rgb8", |_| true).unwrap().0, F::Rgb8Unorm);
    }

    #[test]
    fn three_channels_become_four_then_wider() {
        let four = |f: Format| f != F::Rgb8Unorm;
        assert_eq!(pick("RGB8", four).unwrap().0, F::Rgba8Unorm);
        let packed = |f| !matches!(f, F::B10g11r11Ufloat | F::Rgb16Sfloat);
        assert_eq!(
            pick("R11F_G11F_B10F", packed).unwrap(),
            (F::Rgba16Sfloat, Float)
        );
        let one_unorm16 = |f| f == F::Rgba16Unorm || f == F::R16Sfloat;
        assert_eq!(
            pick("R16", one_unorm16).unwrap().0,
            F::Rgba16Unorm,
            "normalized as asked, before float"
        );
        let no_unorm16 = |f| f == F::R16Sfloat;
        assert_eq!(pick("R16", no_unorm16).unwrap().0, F::R16Sfloat);
        let ints = |f| f == F::Rgba32Uint;
        assert_eq!(pick("R8UI", ints).unwrap(), (F::Rgba32Uint, Uint));
    }

    #[test]
    fn unknown_or_impossible_fails() {
        assert!(pick("RGBA7", |_| true).is_err());
        assert!(pick("RGBA8", |_| false).is_err());
    }
}
