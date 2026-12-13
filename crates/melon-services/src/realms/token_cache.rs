//! `UploadTokenCache`: the legacy upload token per Realm, for the whole process.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

static TOKEN_CACHE: Mutex<Option<HashMap<i64, Option<String>>>> = Mutex::new(None);

fn with_cache<T>(f: impl FnOnce(&mut HashMap<i64, Option<String>>) -> T) -> T {
    let mut guard = TOKEN_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    f(guard.get_or_insert_with(HashMap::new))
}

/// `UploadTokenCache.get`.
#[must_use]
pub fn get(realm_id: i64) -> Option<String> {
    with_cache(|cache| cache.get(&realm_id).cloned().flatten())
}

/// `UploadTokenCache.invalidate`.
pub fn invalidate(realm_id: i64) {
    with_cache(|cache| cache.remove(&realm_id));
}

/// `UploadTokenCache.put`.
pub fn put(realm_id: i64, token: Option<String>) {
    with_cache(|cache| cache.insert(realm_id, token));
}

#[cfg(test)]
mod tests {
    #[test]
    fn put_get_invalidate() {
        let realm = 0x70ce_0001;
        assert_eq!(super::get(realm), None);
        super::put(realm, Some("t".into()));
        assert_eq!(super::get(realm).as_deref(), Some("t"));
        super::put(realm, None);
        assert_eq!(super::get(realm), None);
        super::put(realm, Some("u".into()));
        super::invalidate(realm);
        assert_eq!(super::get(realm), None);
    }
}
