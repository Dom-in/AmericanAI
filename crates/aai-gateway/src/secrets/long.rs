//! Secrets longer than one credential-store entry.
//!
//! Windows Credential Manager keeps at most 2560 bytes per entry, which is
//! 1280 characters of UTF-16. Sign-in tokens are often longer. They are split
//! over several entries: the entry under the caller's reference says how many
//! parts there are and which of two sets is current. A new value is written
//! to the other set first, so an interruption leaves the old value readable.

use super::{SecretError, SecretStore};

/// UTF-16 units per entry, with room to spare.
const PART_UNITS: usize = 1000;
const MAX_PARTS: usize = 32;
const HEAD: &str = "parts/1";

struct Head {
    set: char,
    parts: usize,
}

fn part(reference: &str, set: char, index: usize) -> String {
    format!("{reference}.{set}{index}")
}

fn read_head(store: &dyn SecretStore, reference: &str) -> Result<Option<Head>, SecretError> {
    let Some(text) = store.get(reference)? else {
        return Ok(None);
    };
    let damaged = || SecretError::Store(format!("the entry {reference} is damaged"));
    let mut fields = text.split(' ');
    let (Some(HEAD), Some(set), Some(parts), None) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return Err(damaged());
    };
    let set = match set {
        "a" => 'a',
        "b" => 'b',
        _ => return Err(damaged()),
    };
    let parts = parts
        .parse()
        .ok()
        .filter(|n| (1..=MAX_PARTS).contains(n))
        .ok_or_else(damaged)?;
    Ok(Some(Head { set, parts }))
}

fn split(secret: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut units = 0;
    for c in secret.chars() {
        if units + c.len_utf16() > PART_UNITS {
            parts.push(String::new());
            units = 0;
        }
        units += c.len_utf16();
        if let Some(last) = parts.last_mut() {
            last.push(c);
        }
    }
    parts
}

/// Store `secret` under `reference`, replacing an earlier long secret there.
/// Read it back with [`get_long`]; plain `get` returns only the description
/// of the parts.
pub fn set_long(store: &dyn SecretStore, reference: &str, secret: &str) -> Result<(), SecretError> {
    let parts = split(secret);
    if parts.len() > MAX_PARTS {
        return Err(SecretError::Store("the secret is too long".into()));
    }
    // A damaged head is simply replaced.
    let old = read_head(store, reference).ok().flatten();
    let set = match &old {
        Some(Head { set: 'a', .. }) => 'b',
        _ => 'a',
    };
    for (i, text) in parts.iter().enumerate() {
        store.set(&part(reference, set, i), text)?;
    }
    store.set(reference, &format!("{HEAD} {set} {}", parts.len()))?;
    if let Some(old) = old {
        for i in 0..old.parts {
            store.delete(&part(reference, old.set, i))?;
        }
    }
    Ok(())
}

pub fn get_long(store: &dyn SecretStore, reference: &str) -> Result<Option<String>, SecretError> {
    let Some(head) = read_head(store, reference)? else {
        return Ok(None);
    };
    let mut secret = String::new();
    for i in 0..head.parts {
        let text = store
            .get(&part(reference, head.set, i))?
            .ok_or_else(|| SecretError::Store(format!("a part of {reference} is missing")))?;
        secret.push_str(&text);
    }
    Ok(Some(secret))
}

/// Delete the secret and anything an interrupted write left behind. Every
/// entry is tried; the first failure is returned, and calling again retries.
pub fn delete_long(store: &dyn SecretStore, reference: &str) -> Result<(), SecretError> {
    let mut result = store.delete(reference);
    for set in ['a', 'b'] {
        for i in 0..MAX_PARTS {
            let deleted = store.delete(&part(reference, set, i));
            result = result.and(deleted);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex;
    use std::collections::BTreeMap;

    /// As strict as Windows, and able to fail.
    #[derive(Default)]
    struct Strict {
        map: Mutex<BTreeMap<String, String>>,
        fail_set: Mutex<Option<String>>,
    }

    impl SecretStore for Strict {
        fn get(&self, r: &str) -> Result<Option<String>, SecretError> {
            Ok(self.map.lock().get(r).cloned())
        }
        fn set(&self, r: &str, s: &str) -> Result<(), SecretError> {
            if s.encode_utf16().count() * 2 > 2560 || self.fail_set.lock().as_deref() == Some(r) {
                return Err(SecretError::Store("refused".into()));
            }
            self.map.lock().insert(r.into(), s.into());
            Ok(())
        }
        fn delete(&self, r: &str) -> Result<(), SecretError> {
            self.map.lock().remove(r);
            Ok(())
        }
    }

    #[test]
    fn long_secrets_survive_the_entry_limit() {
        let store = Strict::default();
        for secret in ["", "short", &"x".repeat(5000), &"😀ż".repeat(900)] {
            set_long(&store, "t", secret).unwrap();
            assert_eq!(get_long(&store, "t").unwrap().as_deref(), Some(secret));
        }
        assert!(set_long(&store, "t", &"x".repeat(40_000)).is_err());
        assert_eq!(
            get_long(&store, "t").unwrap().unwrap().chars().count(),
            1800,
            "a refused value must not damage the stored one"
        );
        delete_long(&store, "t").unwrap();
        assert!(store.map.lock().is_empty());
        assert_eq!(get_long(&store, "t").unwrap(), None);
    }

    #[test]
    fn an_interrupted_write_keeps_the_old_value_and_leaves_nothing_after_deletion() {
        let store = Strict::default();
        set_long(&store, "t", &"o".repeat(2500)).unwrap();
        for at in ["t.b2", "t"] {
            *store.fail_set.lock() = Some(at.into());
            assert!(set_long(&store, "t", &"n".repeat(3500)).is_err());
            assert_eq!(get_long(&store, "t").unwrap(), Some("o".repeat(2500)));
        }
        delete_long(&store, "t").unwrap();
        assert!(store.map.lock().is_empty());
    }

    #[test]
    fn damage_is_reported_not_returned() {
        let store = Strict::default();
        store.set("t", "a plain secret").unwrap();
        let error = get_long(&store, "t").unwrap_err().to_string();
        assert!(!error.contains("plain secret"));
        set_long(&store, "t", &"x".repeat(1500)).unwrap();
        store.delete("t.a1").unwrap();
        assert!(get_long(&store, "t").is_err());
    }
}
