//! Vanilla's randomness, drawn the same way: `java.util.Random` and the
//! seeds vanilla makes for it.

mod java;
mod seed;
/// Compiled outside tests too: other crates' tests use it.
#[cfg(any(test, feature = "test-support"))]
pub mod xorshift;

pub use java::{JavaRandom, java_string_hash};
pub use seed::{block_seed, column_seed, unique_seed};
