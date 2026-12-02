//! A struct's on/off fields as one set: an enum's variants, a bit each.

use std::marker::PhantomData;

/// One bit of a [`Bits`] set: a variant of an enum [`bits!`](crate::bits!) makes.
pub trait Bit: Copy + std::fmt::Debug + 'static {
    /// Every bit, in order.
    const ALL: &'static [Self];
    /// Its mask in the set.
    fn mask(self) -> u64;
}

/// Which bits of `T` are on.
pub struct Bits<T: Bit> {
    bits: u64,
    kind: PhantomData<T>,
}

impl<T: Bit> Bits<T> {
    /// None on.
    pub const NONE: Self = Self {
        bits: 0,
        kind: PhantomData,
    };

    /// Just `on` on.
    #[must_use]
    pub fn of(on: &[T]) -> Self {
        on.iter()
            .fold(Self::NONE, |bits, &bit| bits.with(bit, true))
    }

    #[must_use]
    pub fn on(self, bit: T) -> bool {
        self.bits & bit.mask() != 0
    }

    pub fn set(&mut self, bit: T, on: bool) {
        if on {
            self.bits |= bit.mask();
        } else {
            self.bits &= !bit.mask();
        }
    }

    /// These bits with `bit` set to `on`.
    #[must_use]
    pub fn with(mut self, bit: T, on: bool) -> Self {
        self.set(bit, on);
        self
    }

    /// Whether `bit` was on, turning it off.
    pub fn take(&mut self, bit: T) -> bool {
        let was = self.on(bit);
        self.set(bit, false);
        was
    }

    pub fn flip(&mut self, bit: T) {
        self.bits ^= bit.mask();
    }
}

impl<T: Bit> Clone for Bits<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Bit> Copy for Bits<T> {}

impl<T: Bit> PartialEq for Bits<T> {
    fn eq(&self, other: &Self) -> bool {
        self.bits == other.bits
    }
}

impl<T: Bit> Eq for Bits<T> {}

impl<T: Bit> std::hash::Hash for Bits<T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.bits.hash(state);
    }
}

impl<T: Bit> Default for Bits<T> {
    /// None on.
    fn default() -> Self {
        Self::NONE
    }
}

impl<T: Bit> std::fmt::Debug for Bits<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set()
            .entries(T::ALL.iter().filter(|&&bit| self.on(bit)))
            .finish()
    }
}

/// An enum of [`Bit`]s, one per variant (at most 64).
#[macro_export]
macro_rules! bits {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident {
            $($(#[$doc:meta])* $variant:ident,)*
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        $vis enum $name {
            $($(#[$doc])* $variant,)*
        }

        impl $crate::bits::Bit for $name {
            const ALL: &'static [Self] = &[$(Self::$variant),*];

            fn mask(self) -> u64 {
                const { assert!(Self::ALL.len() <= 64) };
                1 << (self as u32)
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::Bits;

    crate::bits! {
        /// Three bits for the tests.
        enum Sample {
            First,
            Second,
            Third,
        }
    }

    #[test]
    fn set_with_flip_and_debug() {
        let mut bits = Bits::of(&[Sample::First, Sample::Third]);
        assert!(bits.on(Sample::First) && !bits.on(Sample::Second) && bits.on(Sample::Third));
        bits.flip(Sample::First);
        bits.set(Sample::Second, true);
        assert_eq!(
            bits,
            Bits::NONE
                .with(Sample::Second, true)
                .with(Sample::Third, true)
        );
        assert_eq!(format!("{bits:?}"), "{Second, Third}");
        assert_eq!(Bits::<Sample>::default(), Bits::NONE);
    }
}
