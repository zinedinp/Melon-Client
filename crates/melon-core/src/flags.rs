//! On/off options as a set: each a variant of an enum, read and written by
//! its `options.txt` key.

use std::fmt::Write as _;
use std::marker::PhantomData;

/// One on/off option of a [`Flags`] set.
pub trait Flag: Copy + Eq + 'static {
    /// Every flag, in the order `options.txt` gets them.
    const ALL: &'static [Self];
    /// Its bit in the set.
    fn bit(self) -> u32;
    /// The `options.txt` key.
    fn key(self) -> &'static str;
    /// Whether vanilla starts with it on.
    fn default_on(self) -> bool;
}

/// Which flags of `T` are on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Flags<T: Flag> {
    bits: u32,
    kind: PhantomData<T>,
}

impl<T: Flag> Flags<T> {
    #[must_use]
    pub fn on(self, flag: T) -> bool {
        self.bits & flag.bit() != 0
    }

    pub fn set(&mut self, flag: T, on: bool) {
        if on {
            self.bits |= flag.bit();
        } else {
            self.bits &= !flag.bit();
        }
    }

    pub fn flip(&mut self, flag: T) {
        self.bits ^= flag.bit();
    }

    /// Takes an `options.txt` line's value when `key` is one of `T`'s.
    pub(crate) fn read(&mut self, key: &str, value: &str) -> bool {
        let Some(&flag) = T::ALL.iter().find(|flag| flag.key() == key) else {
            return false;
        };
        self.set(flag, value == "true");
        true
    }

    /// Appends a `key:true`/`key:false` line per flag.
    pub(crate) fn write(self, out: &mut String) {
        for &flag in T::ALL {
            let _ = writeln!(out, "{}:{}", flag.key(), self.on(flag));
        }
    }
}

impl<T: Flag> Default for Flags<T> {
    /// Vanilla's defaults.
    fn default() -> Self {
        let mut flags = Self {
            bits: 0,
            kind: PhantomData,
        };
        for &flag in T::ALL {
            flags.set(flag, flag.default_on());
        }
        flags
    }
}

impl<T: Flag + std::fmt::Debug> std::fmt::Debug for Flags<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set()
            .entries(T::ALL.iter().filter(|&&flag| self.on(flag)))
            .finish()
    }
}

/// An enum of [`Flag`]s: `Variant = "optionsKey", on|off;` per option.
macro_rules! flags {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident {
            $($(#[$doc:meta])* $variant:ident = $key:literal, $default:ident;)*
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        $vis enum $name {
            $($(#[$doc])* $variant,)*
        }

        impl $crate::flags::Flag for $name {
            const ALL: &'static [Self] = &[$(Self::$variant),*];

            fn bit(self) -> u32 {
                const { assert!(Self::ALL.len() <= 32) };
                1 << (self as u32)
            }

            fn key(self) -> &'static str {
                match self {
                    $(Self::$variant => $key,)*
                }
            }

            fn default_on(self) -> bool {
                match self {
                    $(Self::$variant => flags!(@on $default),)*
                }
            }
        }
    };
    (@on on) => { true };
    (@on off) => { false };
}
pub(crate) use flags;

#[cfg(test)]
mod tests {
    use super::{Flag, Flags};

    flags! {
        /// Two flags for the tests.
        enum Sample {
            First = "first", on;
            Second = "second", off;
        }
    }

    #[test]
    fn defaults_set_flip_and_round_trip() {
        let mut flags = Flags::<Sample>::default();
        assert!(flags.on(Sample::First) && !flags.on(Sample::Second));
        flags.flip(Sample::First);
        flags.set(Sample::Second, true);
        assert!(!flags.on(Sample::First) && flags.on(Sample::Second));
        let mut text = String::new();
        flags.write(&mut text);
        assert_eq!(text, "first:false\nsecond:true\n");
        let mut read = Flags::<Sample>::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once(':')) {
            assert!(read.read(key, value));
        }
        assert_eq!(read, flags);
        assert!(!read.read("third", "true"));
        assert_eq!(Sample::ALL.len(), 2);
    }
}
