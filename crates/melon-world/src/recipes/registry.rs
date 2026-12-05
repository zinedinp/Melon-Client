//! The registries recipes are drawn from (`BuiltInRegistries`): vanilla's
//! entries in vanilla's order, then what mods add.

use std::sync::{OnceLock, PoisonError, RwLock, RwLockReadGuard};

/// An entry of a [`Registry`], told apart from the others by its key.
pub trait Registered: Send + Sync + 'static {
    type Key: PartialEq;

    fn key(&self) -> Self::Key;
}

/// A registry filled at startup. An entry's id is its place, so vanilla's
/// entries keep their network ids and a mod's (as a Fabric server's
/// registry sync numbers them) follow in the order they were registered.
/// Entries live for the whole run, as vanilla's registries do.
pub struct Registry<T: Registered> {
    vanilla: fn() -> Vec<T>,
    entries: OnceLock<RwLock<Vec<&'static T>>>,
}

impl<T: Registered> Registry<T> {
    /// A registry that starts with `vanilla`'s entries.
    pub const fn new(vanilla: fn() -> Vec<T>) -> Self {
        Self {
            vanilla,
            entries: OnceLock::new(),
        }
    }

    fn lock(&self) -> &RwLock<Vec<&'static T>> {
        self.entries.get_or_init(|| {
            let leaked = (self.vanilla)()
                .into_iter()
                .map(|e| &*Box::leak(Box::new(e)))
                .collect();
            RwLock::new(leaked)
        })
    }

    fn read(&self) -> RwLockReadGuard<'_, Vec<&'static T>> {
        self.lock().read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Appends `entry` (`Registry.register`); its id, or `None` when its key is taken.
    pub fn register(&self, entry: T) -> Option<usize> {
        let mut entries = self.lock().write().unwrap_or_else(PoisonError::into_inner);
        let key = entry.key();
        if entries.iter().any(|e| e.key() == key) {
            return None;
        }
        entries.push(Box::leak(Box::new(entry)));
        Some(entries.len() - 1)
    }

    /// The entry with network id `id`.
    #[must_use]
    pub fn get(&self, id: usize) -> Option<&'static T> {
        self.read().get(id).copied()
    }

    /// The id and entry with `key`.
    #[must_use]
    pub fn find(&self, key: &T::Key) -> Option<(usize, &'static T)> {
        self.read()
            .iter()
            .enumerate()
            .find(|(_, e)| e.key() == *key)
            .map(|(id, e)| (id, *e))
    }

    /// The first entry `matches` accepts.
    #[must_use]
    pub fn find_by(&self, matches: impl Fn(&T) -> bool) -> Option<(usize, &'static T)> {
        self.read()
            .iter()
            .enumerate()
            .find(|(_, e)| matches(e))
            .map(|(id, e)| (id, *e))
    }

    /// Every entry, in id order.
    #[must_use]
    pub fn entries(&self) -> Vec<&'static T> {
        self.read().clone()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.read().len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.read().is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Named(&'static str);

    impl Registered for Named {
        type Key = &'static str;

        fn key(&self) -> &'static str {
            self.0
        }
    }

    static NAMES: Registry<Named> = Registry::new(|| vec![Named("a"), Named("b")]);

    #[test]
    fn vanilla_comes_first_and_a_taken_key_is_refused() {
        assert_eq!(NAMES.find(&"b").map(|(id, _)| id), Some(1));
        assert_eq!(NAMES.register(Named("a")), None);
        let id = NAMES.register(Named("mod:c")).expect("free");
        assert!(id >= 2);
        assert_eq!(NAMES.get(id).map(|e| e.0), Some("mod:c"));
    }
}
