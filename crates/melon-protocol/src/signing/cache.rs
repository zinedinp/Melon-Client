//! `MessageSignatureCache`: signatures the server may refer to by index.

use std::collections::{HashSet, VecDeque};

use anyhow::Result;

use super::MessageSignature;
use crate::reader::Reader;

/// `MessageSignatureCache.DEFAULT_CAPACITY`.
const CAPACITY: usize = 128;

/// `MessageSignatureCache` with the default 128 entries.
#[derive(Clone, Debug)]
pub struct SignatureCache {
    entries: Vec<Option<MessageSignature>>,
}

impl Default for SignatureCache {
    fn default() -> Self {
        Self {
            entries: vec![None; CAPACITY],
        }
    }
}

impl SignatureCache {
    /// `unpack`: the entry an id names.
    #[must_use]
    pub fn get(&self, id: usize) -> Option<&MessageSignature> {
        self.entries.get(id)?.as_ref()
    }

    /// `pack`: the id of a signature, if cached.
    #[must_use]
    pub fn id_of(&self, signature: &MessageSignature) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.as_ref() == Some(signature))
    }

    /// `push(body, signature)`: a message's last seen and its own signature move to the front.
    pub fn push(&mut self, last_seen: &[MessageSignature], signature: Option<&MessageSignature>) {
        let mut queue: VecDeque<MessageSignature> = last_seen.iter().cloned().collect();
        queue.extend(signature.cloned());
        let new_entries: HashSet<MessageSignature> = queue.iter().cloned().collect();
        for slot in &mut self.entries {
            let Some(next) = queue.pop_back() else {
                break;
            };
            if let Some(old) = slot.replace(next)
                && !new_entries.contains(&old)
            {
                queue.push_front(old);
            }
        }
    }
}

/// `MessageSignature.Packed`: a full signature, or an id into the receiver's cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PackedSignature {
    Id(usize),
    Full(MessageSignature),
}

impl PackedSignature {
    /// `MessageSignature.Packed.read`.
    ///
    /// # Errors
    ///
    /// When the body is malformed.
    pub fn read(r: &mut Reader<'_>) -> Result<Self> {
        let id = r.var_int()? - 1;
        if id == -1 {
            let bytes: [u8; 256] = r
                .bytes(256)?
                .try_into()
                .map_err(|_| anyhow::anyhow!("signature"))?;
            return Ok(Self::Full(Box::new(bytes)));
        }
        Ok(Self::Id(
            usize::try_from(id).map_err(|_| anyhow::anyhow!("signature id {id}"))?,
        ))
    }

    /// `MessageSignature.pack`: by id when `cache` holds it.
    #[must_use]
    pub fn pack(signature: &MessageSignature, cache: &SignatureCache) -> Self {
        cache
            .id_of(signature)
            .map_or_else(|| Self::Full(signature.clone()), Self::Id)
    }

    /// `MessageSignature.Packed.write`.
    ///
    /// # Errors
    ///
    /// When writing fails.
    pub fn write(&self, buf: &mut Vec<u8>) -> Result<()> {
        use miraculix::cast::Cast;
        match self {
            Self::Id(id) => crate::varint::write_var_int(buf, id.saturating_as::<i32>() + 1)?,
            Self::Full(signature) => {
                crate::varint::write_var_int(buf, 0)?;
                buf.extend_from_slice(&signature[..]);
            }
        }
        Ok(())
    }

    /// `unpack`: `None` for an id the cache doesn't hold.
    #[must_use]
    pub fn unpack(&self, cache: &SignatureCache) -> Option<MessageSignature> {
        match self {
            Self::Id(id) => cache.get(*id).cloned(),
            Self::Full(signature) => Some(signature.clone()),
        }
    }
}
