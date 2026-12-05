//! `LastSeenMessagesTracker`: which signed messages this client acknowledges.

use super::{MessageSignature, signature_checksum};

/// `LastSeenMessages.LAST_SEEN_MESSAGES_MAX_LENGTH`.
const LAST_SEEN_SLOTS: usize = 20;

/// `LastSeenMessages.computeChecksum`.
#[must_use]
pub fn last_seen_checksum(entries: &[MessageSignature]) -> u8 {
    let checksum = entries.iter().fold(1i32, |sum, entry| {
        sum.wrapping_mul(31).wrapping_add(signature_checksum(entry))
    });
    match checksum.to_le_bytes()[0] {
        0 => 1,
        byte => byte,
    }
}

/// `LastSeenTrackedEntry`.
#[derive(Clone, Debug)]
struct Tracked {
    signature: MessageSignature,
    pending: bool,
}

/// `LastSeenMessagesTracker` with vanilla's 20 slots.
#[derive(Clone, Debug, Default)]
pub struct LastSeenTracker {
    slots: [Option<Tracked>; LAST_SEEN_SLOTS],
    tail: usize,
    offset: i32,
    last_tracked: Option<MessageSignature>,
}

/// `LastSeenMessagesTracker.Update`: what a chat packet signs and sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LastSeenUpdate {
    /// `LastSeenMessages`: the signatures the message is signed over.
    pub last_seen: Vec<MessageSignature>,
    pub offset: i32,
    /// `acknowledged`, bit `i` for slot `i` from the oldest.
    pub acknowledged: u32,
    pub checksum: u8,
}

impl LastSeenUpdate {
    /// `LastSeenMessages.Update.STREAM_CODEC`: offset, a 20-bit set and the checksum.
    ///
    /// # Errors
    ///
    /// When writing fails.
    pub fn write(&self, buf: &mut Vec<u8>) -> anyhow::Result<()> {
        crate::varint::write_var_int(buf, self.offset)?;
        buf.extend_from_slice(&self.acknowledged.to_le_bytes()[..3]);
        buf.push(self.checksum);
        Ok(())
    }
}

impl LastSeenTracker {
    /// `addPending`: whether the message was new.
    pub fn add_pending(&mut self, signature: &MessageSignature, was_shown: bool) -> bool {
        if self.last_tracked.as_ref() == Some(signature) {
            return false;
        }
        self.last_tracked = Some(signature.clone());
        let index = self.tail;
        self.tail = (index + 1) % LAST_SEEN_SLOTS;
        self.offset += 1;
        self.slots[index] = was_shown.then(|| Tracked {
            signature: signature.clone(),
            pending: true,
        });
        true
    }

    /// `ignorePending`: a deleted message is no longer acknowledged.
    pub fn ignore_pending(&mut self, signature: &MessageSignature) {
        if let Some(slot) = self.slots.iter_mut().find(|slot| {
            slot.as_ref()
                .is_some_and(|e| e.pending && &e.signature == signature)
        }) {
            *slot = None;
        }
    }

    /// `offset`.
    #[must_use]
    pub fn offset(&self) -> i32 {
        self.offset
    }

    /// `getAndClearOffset`.
    pub fn take_offset(&mut self) -> i32 {
        std::mem::take(&mut self.offset)
    }

    /// `generateAndApplyUpdate`.
    pub fn update(&mut self) -> LastSeenUpdate {
        let offset = self.take_offset();
        let mut acknowledged = 0u32;
        let mut last_seen = Vec::with_capacity(LAST_SEEN_SLOTS);
        for i in 0..LAST_SEEN_SLOTS {
            let index = (self.tail + i) % LAST_SEEN_SLOTS;
            if let Some(entry) = &mut self.slots[index] {
                acknowledged |= 1 << i;
                last_seen.push(entry.signature.clone());
                entry.pending = false;
            }
        }
        let checksum = last_seen_checksum(&last_seen);
        LastSeenUpdate {
            last_seen,
            offset,
            acknowledged,
            checksum,
        }
    }
}
