//! `VarInt` wire format: 7 data bits per byte, high bit = "more bytes follow".

use miraculix::cast::Cast;
use std::io::{self, Read, Write};

/// Writes `value` as a `VarInt`: 7 bits per byte, low first.
///
/// # Errors
///
/// When the writer fails.
pub fn write_var_int(w: &mut impl Write, value: i32) -> io::Result<()> {
    let mut v = value.wrapping_as::<u32>();
    loop {
        if v & !0x7Fu32 == 0 {
            w.write_all(&[v.wrapping_as::<u8>()])?;
            return Ok(());
        }
        w.write_all(&[((v & 0x7F) | 0x80).wrapping_as::<u8>()])?;
        v >>= 7;
    }
}

/// Writes `value` as a `VarLong`: 7 bits per byte, low first.
///
/// # Errors
///
/// When the writer fails.
pub fn write_var_long(w: &mut impl Write, value: i64) -> io::Result<()> {
    let mut v = value.wrapping_as::<u64>();
    while v & !0x7F != 0 {
        w.write_all(&[((v & 0x7F) | 0x80).wrapping_as::<u8>()])?;
        v >>= 7;
    }
    w.write_all(&[v.wrapping_as::<u8>()])
}

pub(crate) fn read_var_int(r: &mut impl Read) -> io::Result<i32> {
    let mut value: i32 = 0;
    let mut shift = 0u32;
    loop {
        let mut byte = [0u8; 1];
        r.read_exact(&mut byte)?;
        let byte = byte[0];
        value |= i32::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
        shift += 7;
        if shift >= 32 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "VarInt too big"));
        }
    }
}
