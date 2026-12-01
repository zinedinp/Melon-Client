//! `MapColor`.

/// `MapColor.col` by id, `0xRRGGBB`.
const COLORS: [u32; 64] = [
    0x0000_0000,
    0x007F_B238,
    0x00F7_E9A3,
    0x00C7_C7C7,
    0x00FF_0000,
    0x00A0_A0FF,
    0x00A7_A7A7,
    0x0000_7C00,
    0x00FF_FFFF,
    0x00A4_A8B8,
    0x0097_6D4D,
    0x0070_7070,
    0x0040_40FF,
    0x008F_7748,
    0x00FF_FCF5,
    0x00D8_7F33,
    0x00B2_4CD8,
    0x0066_99D8,
    0x00E5_E533,
    0x007F_CC19,
    0x00F2_7FA5,
    0x004C_4C4C,
    0x0099_9999,
    0x004C_7F99,
    0x007F_3FB2,
    0x0033_4CB2,
    0x0066_4C33,
    0x0066_7F33,
    0x0099_3333,
    0x0019_1919,
    0x00FA_EE4D,
    0x005C_DBD5,
    0x004A_80FF,
    0x0000_D93A,
    0x0081_5631,
    0x0070_0200,
    0x00D1_B1A1,
    0x009F_5224,
    0x0095_576C,
    0x0070_6C8A,
    0x00BA_8524,
    0x0067_7535,
    0x00A0_4D4E,
    0x0039_2923,
    0x0087_6B62,
    0x0057_5C5C,
    0x007A_4958,
    0x004C_3E5C,
    0x004C_3223,
    0x004C_522A,
    0x008E_3C2E,
    0x0025_1610,
    0x00BD_3031,
    0x0094_3F61,
    0x005C_191D,
    0x0016_7E86,
    0x003A_8E8C,
    0x0056_2C3E,
    0x0014_B485,
    0x0064_6464,
    0x00D8_AF93,
    0x007F_A796,
    0x0000_0000,
    0x0000_0000,
];

/// `MapColor.col` of the colour `id`, black for an unknown one.
#[must_use]
pub fn rgb(id: u8) -> u32 {
    COLORS.get(usize::from(id)).copied().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_match_vanillas() {
        assert_eq!(rgb(0), 0);
        assert_eq!(rgb(1), 0x7F_B238);
        assert_eq!(rgb(2), 0xF7_E9A3);
        assert_eq!(rgb(255), 0);
    }
}
