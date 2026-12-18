//! `Secret<T>`: a value that must not be printed, logged or serialised.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use zeroize::Zeroize;

/// The text every redaction in this crate produces.
pub const REDACTED: &str = "[redacted]";

/// Wraps a sensitive value.
///
/// * `Debug`, `Display` and `Serialize` all produce `[redacted]`.
/// * The value is overwritten with zeros when dropped.
/// * Reading it requires an explicit [`Secret::expose`] call, which is easy to
///   find in review.
///
/// `Deserialize` is implemented so a secret can be *received* (for example a
/// password typed into the UI). It can never be sent back out through serde.
///
/// Limits: zeroing covers this buffer only. Copies made by the caller, by the
/// allocator when a `String` grew, or by the OS (swap, crash dumps) are not
/// wiped.
pub struct Secret<T: Zeroize>(T);

impl<T: Zeroize> Secret<T> {
    pub fn new(value: T) -> Self {
        Self(value)
    }

    /// Borrow the secret. Do not log, format or store the result.
    pub fn expose(&self) -> &T {
        &self.0
    }
}

impl<T: Zeroize> Drop for Secret<T> {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl<T: Zeroize + Clone> Clone for Secret<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: Zeroize> From<T> for Secret<T> {
    fn from(value: T) -> Self {
        Self(value)
    }
}

impl From<&str> for Secret<String> {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl<T: Zeroize> fmt::Debug for Secret<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

impl<T: Zeroize> fmt::Display for Secret<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

impl<T: Zeroize> Serialize for Secret<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(REDACTED)
    }
}

impl<'de, T: Zeroize + Deserialize<'de>> Deserialize<'de> for Secret<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        T::deserialize(d).map(Self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_prints_or_serialises_the_value() {
        let s = Secret::new("hunter2-correct-horse".to_string());
        assert_eq!(format!("{s}"), REDACTED);
        assert_eq!(format!("{s:?}"), REDACTED);
        assert_eq!(format!("{:?}", Some(&s)), "Some([redacted])");
        assert_eq!(serde_json::to_string(&s).unwrap(), "\"[redacted]\"");
        #[derive(Debug, Serialize)]
        struct Login {
            user: String,
            password: Secret<String>,
        }
        let l = Login {
            user: "ada".into(),
            password: s,
        };
        assert!(!format!("{l:?}").contains("hunter2"));
        assert!(!serde_json::to_string(&l).unwrap().contains("hunter2"));
    }

    #[test]
    fn can_be_received_through_serde_and_exposed_explicitly() {
        let s: Secret<String> = serde_json::from_str("\"pw-from-ui\"").unwrap();
        assert_eq!(s.expose(), "pw-from-ui");
        assert_eq!(s.clone().expose(), "pw-from-ui");
    }

    /// A type whose `zeroize` is observable, to prove `Drop` calls it.
    struct Probe(std::sync::Arc<std::sync::atomic::AtomicBool>);
    impl Zeroize for Probe {
        fn zeroize(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[test]
    fn zeroizes_on_drop() {
        let wiped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        drop(Secret::new(Probe(wiped.clone())));
        assert!(wiped.load(std::sync::atomic::Ordering::SeqCst));
    }
}
