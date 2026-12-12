//! Wraps the byte stream (a `TcpStream`, or the in-memory pipe to the integrated server) with
//! framing, compression and encryption.

use super::crypto::StreamKey;
use super::packet;
use aes::Aes128;
use aes::cipher::KeyIvInit;
use anyhow::Result;
use cfb8::{Decryptor, Encryptor};
use std::io::{self, Read, Write};

/// Anything the protocol can be spoken over.
pub trait Stream: Read + Write + Send {
    /// Splits into independent read and write ends, so one thread can block on reading while
    /// another writes.
    ///
    /// # Errors
    ///
    /// When the OS can't duplicate the stream.
    fn split(self: Box<Self>) -> io::Result<(Box<dyn Read + Send>, Box<dyn Write + Send>)>;
}

impl Stream for std::net::TcpStream {
    fn split(self: Box<Self>) -> io::Result<(Box<dyn Read + Send>, Box<dyn Write + Send>)> {
        let write = self.try_clone()?;
        Ok((self, Box::new(write)))
    }
}

/// The login's connection. Each direction switches encryption and compression on by itself, as
/// vanilla's `Connection.setInboundEncryptionKey`, `setupInboundCompression` and their outbound
/// twins do.
pub struct Connection {
    stream: Box<dyn Stream>,
    read_ahead: ReadAhead,
    encryptor: Option<Encryptor<Aes128>>,
    decryptor: Option<Decryptor<Aes128>>,
    /// The compression threshold of what arrives, or `None` while uncompressed.
    inbound_compression: Option<i32>,
    /// The compression threshold of what is sent, or `None` while uncompressed.
    outbound_compression: Option<i32>,
}

impl Connection {
    pub fn new(stream: impl Stream + 'static) -> Self {
        Self {
            stream: Box::new(stream),
            read_ahead: ReadAhead::default(),
            encryptor: None,
            decryptor: None,
            inbound_compression: None,
            outbound_compression: None,
        }
    }

    /// Decrypts what arrives from this point on, including what is already buffered.
    pub fn enable_inbound_encryption(&mut self, key: &StreamKey) {
        let mut decryptor = Decryptor::new(&key.key.into(), &key.iv.into());
        self.read_ahead.decrypt_rest(&mut decryptor);
        self.decryptor = Some(decryptor);
    }

    /// Encrypts what is written from this point on.
    pub fn enable_outbound_encryption(&mut self, key: &StreamKey) {
        self.encryptor = Some(Encryptor::new(&key.key.into(), &key.iv.into()));
    }

    /// Reads compressed frames from the next packet on.
    pub fn enable_inbound_compression(&mut self, threshold: i32) {
        self.inbound_compression = Some(threshold);
    }

    /// Writes compressed frames from the next packet on.
    pub fn enable_outbound_compression(&mut self, threshold: i32) {
        self.outbound_compression = Some(threshold);
    }

    /// Reads the next packet: its ID and body.
    ///
    /// # Errors
    ///
    /// When the stream fails or the packet is malformed.
    pub fn read_packet(&mut self) -> Result<(i32, Vec<u8>)> {
        packet::read_packet(self, self.inbound_compression)
    }

    /// Writes one packet, compressed past the threshold.
    ///
    /// # Errors
    ///
    /// When the stream fails.
    pub fn write_packet(
        &mut self,
        id: i32,
        write_body: impl FnOnce(&mut Vec<u8>) -> Result<()>,
    ) -> Result<()> {
        packet::write_packet(self, self.outbound_compression, id, write_body)
    }
}

impl Read for Connection {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.read_ahead
            .read(&mut *self.stream, self.decryptor.as_mut(), buf)
    }
}

impl Write for Connection {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write_all(buf)?;
        Ok(buf.len())
    }

    /// See `write_encrypted`.
    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        write_encrypted(&mut *self.stream, self.encryptor.as_mut(), buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

impl Connection {
    /// Splits once logged in.
    ///
    /// # Errors
    ///
    /// When the stream can't be split.
    pub fn into_split(self) -> io::Result<(ReadHalf, WriteHalf)> {
        let (read, write) = self.stream.split()?;
        Ok((
            ReadHalf {
                stream: read,
                read_ahead: self.read_ahead,
                decryptor: self.decryptor,
                compression: self.inbound_compression,
            },
            WriteHalf {
                stream: write,
                encryptor: self.encryptor,
                compression: self.outbound_compression,
                play: false,
                failed: None,
            },
        ))
    }
}

pub struct ReadHalf {
    stream: Box<dyn Read + Send>,
    read_ahead: ReadAhead,
    decryptor: Option<Decryptor<Aes128>>,
    compression: Option<i32>,
}

impl Read for ReadHalf {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.read_ahead
            .read(&mut *self.stream, self.decryptor.as_mut(), buf)
    }
}

impl ReadHalf {
    /// Reads the next packet: its ID and body.
    ///
    /// # Errors
    ///
    /// When the stream fails or the packet is malformed.
    pub fn read_packet(&mut self) -> Result<(i32, Vec<u8>)> {
        packet::read_packet(self, self.compression)
    }
}

pub struct WriteHalf {
    stream: Box<dyn Write + Send>,
    encryptor: Option<Encryptor<Aes128>>,
    compression: Option<i32>,
    /// Past the configuration phase.
    pub play: bool,
    /// A write failed (or timed out) partway, so the stream is cut off mid-packet.
    failed: Option<io::ErrorKind>,
}

impl WriteHalf {
    #[must_use]
    pub fn compression(&self) -> Option<i32> {
        self.compression
    }

    /// Why writing stopped: every write after a failed one fails the same way.
    #[must_use]
    pub fn failed(&self) -> Option<io::ErrorKind> {
        self.failed
    }

    /// Writes one packet, compressed past the threshold.
    ///
    /// # Errors
    ///
    /// When the stream fails.
    pub fn write_packet(
        &mut self,
        id: i32,
        write_body: impl FnOnce(&mut Vec<u8>) -> Result<()>,
    ) -> Result<()> {
        packet::write_packet(self, self.compression, id, write_body)
    }
}

impl Write for WriteHalf {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write_all(buf)?;
        Ok(buf.len())
    }

    /// See `write_encrypted`.
    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        if let Some(kind) = self.failed {
            return Err(io::Error::new(kind, "an earlier write failed"));
        }
        let written = write_encrypted(&mut *self.stream, self.encryptor.as_mut(), buf);
        if let Err(e) = &written {
            self.failed = Some(e.kind());
        }
        written
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

/// Bytes read from the stream but not yet taken.
#[derive(Default)]
struct ReadAhead {
    buf: Vec<u8>,
    pos: usize,
}

impl ReadAhead {
    /// How much one refill asks the stream for.
    const CAPACITY: usize = 64 * 1024;

    /// Bytes that arrived after the switch to encryption but were read before it.
    fn decrypt_rest(&mut self, decryptor: &mut Decryptor<Aes128>) {
        decryptor.decrypt(&mut self.buf[self.pos..]);
    }

    /// Hands out buffered bytes first, and refills only when they run out.
    fn read(
        &mut self,
        stream: &mut (impl Read + ?Sized),
        decryptor: Option<&mut Decryptor<Aes128>>,
        out: &mut [u8],
    ) -> io::Result<usize> {
        if self.pos == self.buf.len() {
            if out.len() >= Self::CAPACITY {
                return read_decrypted(stream, decryptor, out);
            }
            self.buf.resize(Self::CAPACITY, 0);
            self.pos = 0;
            match read_decrypted(stream, decryptor, &mut self.buf) {
                Ok(n) => self.buf.truncate(n),
                Err(e) => {
                    self.buf.clear();
                    return Err(e);
                }
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// Reads, then decrypts what arrived when encryption is on.
fn read_decrypted(
    stream: &mut (impl Read + ?Sized),
    decryptor: Option<&mut Decryptor<Aes128>>,
    buf: &mut [u8],
) -> io::Result<usize> {
    let n = stream.read(buf)?;
    if let Some(decryptor) = decryptor {
        decryptor.decrypt(&mut buf[..n]);
    }
    Ok(n)
}

/// Encrypts the whole buffer once, when encryption is on, then writes it.
fn write_encrypted(
    stream: &mut (impl Write + ?Sized),
    encryptor: Option<&mut Encryptor<Aes128>>,
    buf: &[u8],
) -> io::Result<()> {
    match encryptor {
        Some(encryptor) => {
            let mut ciphertext = buf.to_vec();
            encryptor.encrypt(&mut ciphertext);
            stream.write_all(&ciphertext)
        }
        None => stream.write_all(buf),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::write_packet;
    use miraculix::cast::Cast;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    /// A stream whose incoming bytes the test adds as it goes.
    #[derive(Clone)]
    struct Trickle {
        incoming: Arc<Mutex<VecDeque<u8>>>,
        step: usize,
        reads: Arc<Mutex<usize>>,
        written: Arc<Mutex<Vec<u8>>>,
    }

    impl Trickle {
        fn new(step: usize) -> Self {
            Self {
                incoming: Arc::default(),
                step,
                reads: Arc::default(),
                written: Arc::default(),
            }
        }

        fn push(&self, bytes: &[u8]) {
            self.incoming.lock().unwrap().extend(bytes);
        }
    }

    impl Read for Trickle {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            *self.reads.lock().unwrap() += 1;
            let mut incoming = self.incoming.lock().unwrap();
            let n = buf.len().min(self.step).min(incoming.len());
            for (slot, byte) in buf.iter_mut().zip(incoming.drain(..n)) {
                *slot = byte;
            }
            Ok(n)
        }
    }

    impl Write for Trickle {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.written.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Stream for Trickle {
        fn split(self: Box<Self>) -> io::Result<(Box<dyn Read + Send>, Box<dyn Write + Send>)> {
            Ok((self.clone(), self))
        }
    }

    /// A stream whose writes time out, as to a server that stopped reading.
    struct Stalled;

    impl Read for Stalled {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Ok(0)
        }
    }

    impl Write for Stalled {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::TimedOut.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Stream for Stalled {
        fn split(self: Box<Self>) -> io::Result<(Box<dyn Read + Send>, Box<dyn Write + Send>)> {
            Ok((Box::new(Stalled), self))
        }
    }

    #[test]
    fn a_timed_out_write_fails_every_later_one() {
        let (_, mut writer) = Connection::new(Stalled).into_split().unwrap();
        assert_eq!(writer.failed(), None);
        assert!(writer.write_packet(1, |_| Ok(())).is_err());
        assert_eq!(writer.failed(), Some(io::ErrorKind::TimedOut));
        assert!(writer.write_packet(2, |_| Ok(())).is_err());
    }

    fn packet(id: i32, body: &[u8]) -> Vec<u8> {
        packet_with(None, id, body)
    }

    fn packet_with(compression: Option<i32>, id: i32, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        write_packet(&mut out, compression, id, |buf| {
            buf.extend_from_slice(body);
            Ok(())
        })
        .unwrap();
        out
    }

    #[test]
    fn packets_survive_any_delivery_size() {
        for step in [1, 3, 7, 1 << 20] {
            let stream = Trickle::new(step);
            let big = vec![0xAB; 200_000];
            stream.push(&packet(1, b"hello"));
            stream.push(&packet(2, &big));
            stream.push(&packet(3, b""));
            let mut conn = Connection::new(stream);
            assert_eq!(conn.read_packet().unwrap(), (1, b"hello".to_vec()));
            assert_eq!(conn.read_packet().unwrap(), (2, big));
            assert_eq!(conn.read_packet().unwrap(), (3, Vec::new()));
        }
    }

    #[test]
    fn small_packets_take_one_read_not_one_per_byte() {
        let stream = Trickle::new(usize::MAX);
        for i in 0..100 {
            stream.push(&packet(i, &[i.wrapping_as::<u8>(); 300]));
        }
        let reads = Arc::clone(&stream.reads);
        let mut conn = Connection::new(stream);
        for i in 0..100 {
            assert_eq!(conn.read_packet().unwrap().0, i);
        }
        assert_eq!(*reads.lock().unwrap(), 1);
    }

    const KEY: StreamKey = StreamKey {
        key: [7; 16],
        iv: [8; 16],
    };

    fn encryptor(key: &StreamKey) -> Encryptor<Aes128> {
        Encryptor::new(&key.key.into(), &key.iv.into())
    }

    #[test]
    fn encryption_starts_exactly_at_the_switch() {
        let stream = Trickle::new(5);
        let incoming = stream.clone();
        let mut conn = Connection::new(stream);

        incoming.push(&packet(1, b"plain"));
        assert_eq!(conn.read_packet().unwrap(), (1, b"plain".to_vec()));
        conn.enable_inbound_encryption(&KEY);

        let mut cipher = encryptor(&KEY);
        let mut secret = packet(2, b"secret");
        secret.extend(packet(3, &vec![9; 70_000]));
        cipher.encrypt(&mut secret);
        incoming.push(&secret);

        assert_eq!(conn.read_packet().unwrap(), (2, b"secret".to_vec()));
        let (mut reader, _) = conn.into_split().unwrap();
        assert_eq!(reader.read_packet().unwrap(), (3, vec![9; 70_000]));
    }

    #[test]
    fn encryption_applies_to_bytes_already_buffered() {
        let stream = Trickle::new(usize::MAX);
        let mut secret = packet(2, b"secret");
        encryptor(&KEY).encrypt(&mut secret);
        let mut wire = packet(1, b"plain");
        wire.extend(secret);
        stream.push(&wire);

        let mut conn = Connection::new(stream);
        assert_eq!(conn.read_packet().unwrap(), (1, b"plain".to_vec()));
        conn.enable_inbound_encryption(&KEY);
        assert_eq!(conn.read_packet().unwrap(), (2, b"secret".to_vec()));
    }

    #[test]
    fn compression_survives_encryption_and_the_split() {
        let threshold = 64;
        let stream = Trickle::new(7);
        let incoming = stream.clone();
        let mut conn = Connection::new(stream);

        incoming.push(&packet(1, b"plain"));
        assert_eq!(conn.read_packet().unwrap(), (1, b"plain".to_vec()));
        conn.enable_inbound_compression(threshold);
        conn.enable_inbound_encryption(&KEY);

        let mut cipher = encryptor(&KEY);
        let mut secret = packet_with(Some(threshold), 2, b"tiny");
        secret.extend(packet_with(Some(threshold), 3, &vec![9; 70_000]));
        cipher.encrypt(&mut secret);
        incoming.push(&secret);

        assert_eq!(conn.read_packet().unwrap(), (2, b"tiny".to_vec()));
        let (mut reader, _) = conn.into_split().unwrap();
        assert_eq!(reader.read_packet().unwrap(), (3, vec![9; 70_000]));
    }

    /// Vanilla's `applyConnectionOptions`: inbound first, the answer still in the old mode, then
    /// outbound. Each direction has its own key and IV.
    #[test]
    fn each_direction_switches_by_itself() {
        let outbound = StreamKey {
            key: [1; 16],
            iv: [2; 16],
        };
        let threshold = 64;
        let stream = Trickle::new(usize::MAX);
        let incoming = stream.clone();
        let written = Arc::clone(&stream.written);
        let mut conn = Connection::new(stream);
        let mut server_cipher = encryptor(&KEY);

        // `apply_options(encryption)` -> `options_applied` in the clear.
        conn.enable_inbound_encryption(&KEY);
        conn.write_packet(5, |_| Ok(())).unwrap();
        assert_eq!(*written.lock().unwrap(), packet(5, b""));
        conn.enable_outbound_encryption(&outbound);

        let mut finished = packet(2, b"finished");
        server_cipher.encrypt(&mut finished);
        incoming.push(&finished);
        assert_eq!(conn.read_packet().unwrap(), (2, b"finished".to_vec()));

        // `login_finished(compression)` -> `login_acknowledged` encrypted, uncompressed.
        conn.enable_inbound_compression(threshold);
        conn.write_packet(3, |_| Ok(())).unwrap();
        conn.enable_outbound_compression(threshold);
        conn.write_packet(4, |buf| {
            buf.extend_from_slice(&[6; 300]);
            Ok(())
        })
        .unwrap();
        let mut sent = packet(5, b"");
        let mut client_cipher = encryptor(&outbound);
        let mut acknowledged = packet(3, b"");
        acknowledged.extend(packet_with(Some(threshold), 4, &[6; 300]));
        client_cipher.encrypt(&mut acknowledged);
        sent.extend(acknowledged);
        assert_eq!(*written.lock().unwrap(), sent);

        let mut compressed = packet_with(Some(threshold), 7, &[7; 8_000]);
        server_cipher.encrypt(&mut compressed);
        incoming.push(&compressed);
        assert_eq!(conn.read_packet().unwrap(), (7, vec![7; 8_000]));
    }

    #[test]
    fn compression_applies_to_bytes_already_buffered() {
        let threshold = 64;
        let stream = Trickle::new(usize::MAX);
        let mut threshold_body = Vec::new();
        crate::varint::write_var_int(&mut threshold_body, threshold).unwrap();
        let mut wire = packet(3, &threshold_body);
        wire.extend(packet_with(Some(threshold), 2, &[9; 300]));
        stream.push(&wire);

        let mut conn = Connection::new(stream);
        let (id, body) = conn.read_packet().unwrap();
        assert_eq!(id, 3);
        assert_eq!(body, threshold_body);
        conn.enable_inbound_compression(threshold);
        assert_eq!(conn.read_packet().unwrap(), (2, vec![9; 300]));
    }
}
