//! Typed packet-body reader and the small writers used to build bodies.

use super::varint::{read_var_int, write_var_int};
use anyhow::{Result, bail};
use miraculix::cast::Cast;
use std::io::{Read, Write};

/// Writes a `VarInt`-prefixed UTF-8 string.
///
/// # Errors
///
/// When the writer fails.
pub fn write_string(w: &mut impl Write, s: &str) -> Result<()> {
    write_var_int(w, s.len().wrapping_as::<i32>())?;
    w.write_all(s.as_bytes())?;
    Ok(())
}

/// Writes a bool as one byte.
///
/// # Errors
///
/// When the writer fails.
pub fn write_bool(w: &mut impl Write, b: bool) -> Result<()> {
    w.write_all(&[u8::from(b)])?;
    Ok(())
}

/// `LpVec3.write`.
///
/// # Errors
///
/// When the writer fails.
pub fn write_lp_vec3(w: &mut impl Write, value: [f64; 3]) -> Result<()> {
    const LIMIT: f64 = 1.717_986_918_3e10;
    let [x, y, z] = value.map(|v| {
        if v.is_nan() {
            0.0
        } else {
            v.clamp(-LIMIT, LIMIT)
        }
    });
    let longest = x.abs().max(y.abs()).max(z.abs());
    if longest < 3.051_944_088_384_301e-5 {
        w.write_all(&[0])?;
        return Ok(());
    }
    let scale = longest.ceil().saturating_as::<u64>();
    let partial = scale & 3 != scale;
    let markers = if partial { scale & 3 | 4 } else { scale };
    let scale_f = scale.nearest_as::<f64>();
    let pack = |v: f64| {
        ((v / scale_f * 0.5 + 0.5) * 32766.0)
            .round()
            .saturating_as::<u64>()
    };
    let buffer = markers | pack(x) << 3 | pack(y) << 18 | pack(z) << 33;
    w.write_all(&[
        buffer.wrapping_as::<u8>(),
        (buffer >> 8).wrapping_as::<u8>(),
    ])?;
    w.write_all(&((buffer >> 16).wrapping_as::<u32>()).to_be_bytes())?;
    if partial {
        write_var_int(w, (scale >> 2).wrapping_as::<i32>())?;
    }
    Ok(())
}

/// Writes a UUID as its 16 bytes.
///
/// # Errors
///
/// When the writer fails.
pub fn write_uuid(w: &mut impl Write, uuid: &uuid::Uuid) -> Result<()> {
    w.write_all(uuid.as_bytes())?;
    Ok(())
}

/// Writes a big-endian float.
///
/// # Errors
///
/// When the writer fails.
pub fn write_f32_be(w: &mut impl Write, v: f32) -> Result<()> {
    w.write_all(&v.to_be_bytes())?;
    Ok(())
}

/// Typed cursor over one packet body (the bytes after the packet-ID `VarInt`).
pub struct Reader<'a> {
    buf: &'a [u8],
}

impl<'a> Reader<'a> {
    #[must_use]
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf }
    }

    /// A `VarInt`.
    ///
    /// # Errors
    ///
    /// When the body ends first or the `VarInt` is longer than 5 bytes.
    pub fn var_int(&mut self) -> Result<i32> {
        Ok(read_var_int(&mut self.buf)?)
    }

    /// `ByteBufCodecs.readCount`: a collection's size, an error past `max`.
    /// A negative size is an error too, as vanilla's allocation of it throws.
    ///
    /// # Errors
    ///
    /// When the body ends first, or the size is negative or past `max`.
    pub fn count(&mut self, max: usize) -> Result<usize> {
        let count = self.var_int()?;
        match usize::try_from(count) {
            Ok(n) if n <= max => Ok(n),
            Ok(n) => bail!("{n} elements exceeded max size of: {max}"),
            Err(_) => bail!("negative element count {count}"),
        }
    }

    /// `ByteBufCodecs.list()`: a collection's size, limited only by the `VarInt`.
    ///
    /// # Errors
    ///
    /// As [`Self::count`].
    pub fn list_count(&mut self) -> Result<usize> {
        self.count(i32::MAX as usize)
    }

    /// `FriendlyByteBuf.readVarIntArray()`: at most as many entries as bytes remain.
    ///
    /// # Errors
    ///
    /// As [`Self::count`].
    pub fn var_int_array_count(&mut self) -> Result<usize> {
        let max = self.buf.len();
        self.count(max)
    }

    /// One byte.
    ///
    /// # Errors
    ///
    /// When the body has ended.
    pub fn u8(&mut self) -> Result<u8> {
        let mut b = [0u8; 1];
        self.buf.read_exact(&mut b)?;
        Ok(b[0])
    }

    /// A byte, true unless 0.
    ///
    /// # Errors
    ///
    /// When the body has ended.
    pub fn bool(&mut self) -> Result<bool> {
        Ok(self.u8()? != 0)
    }

    /// A big-endian short.
    ///
    /// # Errors
    ///
    /// When the body ends first.
    pub fn i16_be(&mut self) -> Result<i16> {
        let mut b = [0u8; 2];
        self.buf.read_exact(&mut b)?;
        Ok(i16::from_be_bytes(b))
    }

    /// A big-endian int.
    ///
    /// # Errors
    ///
    /// When the body ends first.
    pub fn i32_be(&mut self) -> Result<i32> {
        let mut b = [0u8; 4];
        self.buf.read_exact(&mut b)?;
        Ok(i32::from_be_bytes(b))
    }

    /// A big-endian long.
    ///
    /// # Errors
    ///
    /// When the body ends first.
    pub fn i64_be(&mut self) -> Result<i64> {
        let mut b = [0u8; 8];
        self.buf.read_exact(&mut b)?;
        Ok(i64::from_be_bytes(b))
    }

    /// `VarLong`: 7 bits per byte, low first, up to 10 bytes.
    ///
    /// # Errors
    ///
    /// When the body ends first or the `VarLong` is longer than 10 bytes.
    pub fn var_long(&mut self) -> Result<i64> {
        let mut value = 0i64;
        for shift in (0..70).step_by(7) {
            let byte = self.u8()?;
            value |= i64::from(byte & 0x7F) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        anyhow::bail!("VarLong is too long")
    }

    /// `BlockPos.STREAM_CODEC`.
    ///
    /// # Errors
    ///
    /// When the body ends first.
    pub fn block_pos(&mut self) -> Result<[i32; 3]> {
        Ok(unpack_block_pos(self.i64_be()?))
    }

    /// A big-endian float.
    ///
    /// # Errors
    ///
    /// When the body ends first.
    pub fn f32_be(&mut self) -> Result<f32> {
        let mut b = [0u8; 4];
        self.buf.read_exact(&mut b)?;
        Ok(f32::from_be_bytes(b))
    }

    /// A big-endian double.
    ///
    /// # Errors
    ///
    /// When the body ends first.
    pub fn f64_be(&mut self) -> Result<f64> {
        let mut b = [0u8; 8];
        self.buf.read_exact(&mut b)?;
        Ok(f64::from_be_bytes(b))
    }

    /// `LpVec3.read`.
    ///
    /// # Errors
    ///
    /// When the body ends first.
    pub fn lp_vec3(&mut self) -> Result<[f64; 3]> {
        let lowest = u64::from(self.u8()?);
        if lowest == 0 {
            return Ok([0.0; 3]);
        }
        let middle = u64::from(self.u8()?);
        let highest = u64::from((self.i32_be()?).wrapping_as::<u32>());
        let packed = highest << 16 | middle << 8 | lowest;
        let mut scale = lowest & 3;
        if lowest & 4 != 0 {
            scale |= u64::from((self.var_int()?).wrapping_as::<u32>()) << 2;
        }
        let unpack =
            |bits: u64| ((bits & 0x7FFF).nearest_as::<f64>()).min(32766.0) * 2.0 / 32766.0 - 1.0;
        let scale = scale.nearest_as::<f64>();
        Ok([
            unpack(packed >> 3) * scale,
            unpack(packed >> 18) * scale,
            unpack(packed >> 33) * scale,
        ])
    }

    /// Three big-endian doubles (`Vec3.STREAM_CODEC`).
    ///
    /// # Errors
    ///
    /// When the body ends first.
    pub fn vec3_f64(&mut self) -> Result<[f64; 3]> {
        Ok([self.f64_be()?, self.f64_be()?, self.f64_be()?])
    }

    /// A string of at most vanilla's default 32767 characters.
    ///
    /// # Errors
    ///
    /// As [`Self::string_max`].
    pub fn string(&mut self) -> Result<String> {
        self.string_max(32767)
    }

    /// A string of at most `max_chars` characters, checked the way vanilla's `readUtf` does.
    ///
    /// # Errors
    ///
    /// When the body ends first or the string is longer than allowed.
    pub fn string_max(&mut self, max_chars: usize) -> Result<String> {
        let len = self.var_int()?;
        let max_bytes = max_chars.saturating_mul(3);
        let Ok(len) = usize::try_from(len) else {
            bail!("string length {len} is less than zero");
        };
        if len > max_bytes {
            bail!("string of {len} bytes is longer than the {max_bytes} allowed");
        }
        let bytes = self.bytes(len)?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if text.chars().count() > max_chars {
            bail!("string is longer than the {max_chars} characters allowed");
        }
        Ok(text)
    }

    /// `FriendlyByteBuf.readIdentifier`: a namespaced id, `minecraft` without a namespace.
    ///
    /// # Errors
    ///
    /// When the string is unreadable or has characters vanilla's `Identifier` refuses.
    pub fn identifier(&mut self) -> Result<String> {
        let text = self.string()?;
        let (namespace, path) = match text.split_once(':') {
            Some(("", path)) => ("minecraft", path),
            Some((namespace, path)) => (namespace, path),
            None => ("minecraft", text.as_str()),
        };
        let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-.".contains(c);
        if !namespace.chars().all(plain) || !path.chars().all(|c| plain(c) || c == '/') {
            bail!("not an identifier: {text}");
        }
        Ok(format!("{namespace}:{path}"))
    }

    /// Skips `n` bytes.
    ///
    /// # Errors
    ///
    /// When fewer than `n` remain.
    pub fn skip(&mut self, n: usize) -> Result<()> {
        if n > self.buf.len() {
            bail!("tried to skip {n} bytes but only {} remain", self.buf.len());
        }
        self.buf = &self.buf[n..];
        Ok(())
    }

    /// `UUIDUtil.STREAM_CODEC`: two big-endian longs.
    ///
    /// # Errors
    ///
    /// When the body ends first.
    pub fn uuid(&mut self) -> Result<uuid::Uuid> {
        let high = (self.i64_be()?).wrapping_as::<u64>();
        let low = (self.i64_be()?).wrapping_as::<u64>();
        Ok(uuid::Uuid::from_u64_pair(high, low))
    }

    /// Reads `n` raw bytes (the DER public key, verify token or shared secret).
    ///
    /// # Errors
    ///
    /// When fewer than `n` remain.
    pub fn bytes(&mut self, n: usize) -> Result<Vec<u8>> {
        if n > self.buf.len() {
            bail!("tried to read {n} bytes but only {} remain", self.buf.len());
        }
        let mut out = vec![0u8; n];
        self.buf.read_exact(&mut out)?;
        Ok(out)
    }

    /// The unread bytes, for a decoder that reads straight from a slice.
    pub fn remaining(&mut self) -> &mut &'a [u8] {
        &mut self.buf
    }

    /// Splits off and returns the next `n` bytes as their own sub-slice.
    ///
    /// # Errors
    ///
    /// When fewer than `n` remain.
    pub fn slice(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.buf.len() {
            bail!("tried to read {n} bytes but only {} remain", self.buf.len());
        }
        let (head, tail) = self.buf.split_at(n);
        self.buf = tail;
        Ok(head)
    }

    /// The next `n` bytes as a reader of their own.
    ///
    /// # Errors
    ///
    /// When fewer than `n` remain.
    pub fn take(&mut self, n: usize) -> Result<Reader<'a>> {
        if n > self.buf.len() {
            bail!("tried to take {n} bytes but only {} remain", self.buf.len());
        }
        let (head, tail) = self.buf.split_at(n);
        self.buf = tail;
        Ok(Reader::new(head))
    }
}

/// `ByteBufCodecs.MAX_INITIAL_COLLECTION_SIZE`: what a decoder reserves at most up front.
pub(crate) const MAX_INITIAL_COLLECTION_SIZE: usize = 65_536;

/// Room to reserve for `count` elements, as vanilla's `Math.min(count, 65536)`.
#[must_use]
pub fn initial_capacity(count: usize) -> usize {
    count.min(MAX_INITIAL_COLLECTION_SIZE)
}

/// `BlockPos.of(long)`.
#[must_use]
pub fn unpack_block_pos(packed: i64) -> [i32; 3] {
    [
        (packed >> 38) as i32,
        (packed << 52 >> 52) as i32,
        (packed << 26 >> 38) as i32,
    ]
}

/// `BlockPos.asLong`: x in the top 26 bits, z in the next 26, y in the low 12.
#[must_use]
pub fn pack_block_pos([x, y, z]: [i32; 3]) -> i64 {
    ((i64::from(x) & 0x3FF_FFFF) << 38)
        | ((i64::from(z) & 0x3FF_FFFF) << 12)
        | (i64::from(y) & 0xFFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lp_vec3_round_trips_within_its_precision() {
        for v in [
            [0.0; 3],
            [0.3, -0.45, 0.05],
            [1.2, 0.0, -0.7],
            [-7.5, 3.25, 40.0],
        ] {
            let mut buf = Vec::new();
            write_lp_vec3(&mut buf, v).unwrap();
            let back = Reader::new(&buf).lp_vec3().unwrap();
            let longest = v.iter().fold(0.0f64, |m, a| m.max(a.abs())).ceil().max(1.0);
            for (a, b) in v.iter().zip(back) {
                assert!(
                    (a - b).abs() <= longest / 16000.0,
                    "{v:?} came back as {back:?}"
                );
            }
        }
    }

    #[test]
    fn packed_block_pos_round_trips() {
        for pos in [[0, 0, 0], [1, 2, 3], [-12, 64, 80], [100, -60, -200]] {
            assert_eq!(unpack_block_pos(pack_block_pos(pos)), pos);
        }
    }

    #[test]
    fn counts_past_the_limit_or_below_zero_fail() {
        assert_eq!(Reader::new(&[3]).count(3).unwrap(), 3);
        assert!(Reader::new(&[4]).count(3).is_err());
        assert!(
            Reader::new(&[0xff, 0xff, 0xff, 0xff, 0x0f])
                .list_count()
                .is_err()
        );
        assert_eq!(
            Reader::new(&[0xff, 0xff, 0xff, 0xff, 0x07])
                .list_count()
                .unwrap(),
            i32::MAX as usize
        );
        assert_eq!(Reader::new(&[2, 1, 1]).var_int_array_count().unwrap(), 2);
        assert!(Reader::new(&[3, 1]).var_int_array_count().is_err());
    }

    #[test]
    fn an_identifier_is_minecrafts_without_a_namespace() {
        let read = |text: &str| {
            let mut body = Vec::new();
            write_string(&mut body, text).unwrap();
            Reader::new(&body).identifier()
        };
        for (text, id) in [
            ("token", "minecraft:token"),
            (":token", "minecraft:token"),
            ("lobby:a/b_c-d.e", "lobby:a/b_c-d.e"),
        ] {
            assert_eq!(read(text).unwrap(), id);
        }
        for text in ["Not Valid", "a/b:c", "a:b:c", "a:B"] {
            assert!(read(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn strings_are_checked_before_allocating() {
        for prefix in [
            &[0xff, 0xff, 0xff, 0xff, 0x0f][..],
            &[0xff, 0xff, 0xff, 0x7f][..],
        ] {
            assert!(Reader::new(prefix).string().is_err());
        }
        assert!(Reader::new(&[5, b'a']).string().is_err());
        assert!(
            Reader::new(&[4, b'a', b'b', b'c', b'd'])
                .string_max(1)
                .is_err()
        );
        assert_eq!(Reader::new(&[2, b'h', b'i']).string().unwrap(), "hi");
        assert_eq!(Reader::new(&[2, b'a', 0xE4]).string().unwrap(), "a\u{FFFD}");
    }
}
