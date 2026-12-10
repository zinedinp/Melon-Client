//! The heap by side: what the game (Melon) and its integrated server
//! (Pumpkin) hold, counted as they allocate. The binary installs
//! [`SideCounting`] as its global allocator; F3 reads [`usage`].
//!
//! A thread is the server's when its name is one of the server's threads
//! ([`SERVER_THREADS`]), read once, at its first allocation: std names a
//! thread before it allocates, and on Linux an unnamed thread keeps the name
//! of the thread that started it. Bytes count for the side of the thread
//! that allocates them and come off the side of the thread that frees them,
//! so an allocation one side makes and the other frees moves bytes between
//! them; the total stays exact. Nothing is stored per allocation.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

/// Name prefixes of the server's threads, cut to the 15 bytes Linux keeps
/// of a name. The global rayon pool is the server's: the integrated server
/// builds it, and the game only searches the creative inventory there.
const SERVER_THREADS: &[&str] = &[
    "integrated-serv",
    "server-worker",
    "Rayon-Worker-",
    "Simulation-",
    "Compute-",
    "ChunkGen-",
    "ChunkIO-",
    "Schedule",
    "Server-Ticker",
    "Stronghold-Ring",
    "Thread-Joiner",
    "native-wit-expo",
];

/// A thread's bytes go into the shared counts once they are this far from
/// zero, so the threads seldom write them; a thread that ends leaves less
/// than this uncounted.
const FLUSH_BYTES: isize = 64 << 10;

const UNKNOWN: u8 = 0;
const CLIENT: u8 = 1;
const SERVER: u8 = 2;

/// A side's bytes, on a cache line (two, where the prefetcher pairs them) of
/// its own: the server's generation threads writing theirs don't take the
/// game's from the frame thread.
#[repr(align(128))]
struct Held(AtomicIsize);

/// Bytes held by side, indexed by `CLIENT - 1` and `SERVER - 1`.
static HELD: [Held; 2] = [Held(AtomicIsize::new(0)), Held(AtomicIsize::new(0))];
static INSTALLED: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The calling thread's side, `UNKNOWN` until its first allocation.
    static SIDE: Cell<u8> = const { Cell::new(UNKNOWN) };
    /// Bytes the calling thread allocated less those it freed, not yet in [`HELD`].
    static PENDING: Cell<isize> = const { Cell::new(0) };
}

/// Heap bytes the game and the server hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeapUse {
    pub client: u64,
    pub server: u64,
}

/// What each side holds; `None` without [`SideCounting`] installed.
#[must_use]
pub fn usage() -> Option<HeapUse> {
    if !INSTALLED.load(Ordering::Relaxed) {
        return None;
    }
    // Below 0 while one side freed more of the other's bytes than it holds.
    let held = |side: u8| {
        u64::try_from(HELD[usize::from(side - 1)].0.load(Ordering::Relaxed)).unwrap_or(0)
    };
    Some(HeapUse {
        client: held(CLIENT),
        server: held(SERVER),
    })
}

/// The system allocator, counting bytes by side.
pub struct SideCounting;

// SAFETY: every call goes to `System` unchanged; the counting only reads
// and writes constant-initialized thread locals without destructors and
// atomics, and never allocates.
unsafe impl GlobalAlloc for SideCounting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            count(layout.size().cast_signed());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            count(layout.size().cast_signed());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract, passed on.
        unsafe { System.dealloc(ptr, layout) };
        count(-layout.size().cast_signed());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let new = unsafe { System.realloc(ptr, layout, new_size) };
        if !new.is_null() {
            count(new_size.cast_signed() - layout.size().cast_signed());
        }
        new
    }
}

/// Adds `bytes` to the calling thread's side.
#[inline]
fn count(bytes: isize) {
    let side = SIDE.get();
    let side = if side == UNKNOWN { classify() } else { side };
    let pending = PENDING.get() + bytes;
    if pending.unsigned_abs() < FLUSH_BYTES.unsigned_abs() {
        PENDING.set(pending);
        return;
    }
    PENDING.set(0);
    HELD[usize::from(side - 1)]
        .0
        .fetch_add(pending, Ordering::Relaxed);
}

/// Reads the calling thread's name and keeps its side.
#[cold]
fn classify() -> u8 {
    INSTALLED.store(true, Ordering::Relaxed);
    // What reading the name allocates (on Windows, finding the call
    // once) counts for the game, and doesn't come back here.
    SIDE.set(CLIENT);
    let mut buf = [0u8; 64];
    let len = crate::platform::current_thread_name_ascii(&mut buf);
    let name = &buf[..len];
    let side = if SERVER_THREADS
        .iter()
        .any(|prefix| name.starts_with(prefix.as_bytes()))
    {
        SERVER
    } else {
        CLIENT
    };
    SIDE.set(side);
    side
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_prefixes_fit_linux_names() {
        for prefix in SERVER_THREADS {
            assert!(prefix.len() <= 15, "{prefix} is longer than Linux keeps");
        }
    }

    #[test]
    fn a_named_thread_is_classified_by_its_name() {
        let side = |name: &str| {
            std::thread::Builder::new()
                .name(name.to_owned())
                .spawn(|| {
                    let mut buf = [0u8; 64];
                    let len = crate::platform::current_thread_name_ascii(&mut buf);
                    let name = &buf[..len];
                    SERVER_THREADS
                        .iter()
                        .any(|prefix| name.starts_with(prefix.as_bytes()))
                })
                .expect("thread")
                .join()
                .expect("joined")
        };
        assert!(side("ChunkGen-3"));
        assert!(side("integrated-server"));
        assert!(!side("chunk-mesher-1"));
    }
}
