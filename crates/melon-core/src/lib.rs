//! The bottom of the client: what every other Melon crate may use and
//! which uses none of them.
//!
//! - [`math`]: vanilla's `Mth`, angles and the SIMD kernels.
//! - [`util`]: interning, a fast PRNG, base64 and logging.
//! - [`bits`](mod@bits): on/off fields as a set of an enum's variants.
//! - [`cycle`]: values an options button steps through.
//! - [`instances`]: which instance folder the game plays in.
//! - [`music`]: which music plays where.
//! - [`probe`]: the tester's report.

pub mod bits;
pub mod cycle;
pub mod flags;
pub mod instances;
pub mod math;
pub mod music;
pub mod probe;
pub mod util;
