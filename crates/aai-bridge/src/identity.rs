//! Device identity.
//!
//! Every installation has one persistent identity: a [`DeviceId`] and a static
//! key pair for the secure transport. The public half and the id live in the
//! database (`bridge_local_device`); the private half lives only behind the
//! [`KeyStore`] trait (Windows Credential Manager in the application, memory in
//! tests) and never in the database, a config file or a log line.

use crate::error::{BridgeError, BridgeResult};
use aai_core::id::DeviceId;
use aai_storage::{Db, ts};
use data_encoding::HEXLOWER;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

pub const KEY_LEN: usize = 32;

/// A peer's static public key as authenticated by the transport. This is the
/// pinned identity: a session is only ever attributed to the device record that
/// holds exactly this key.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PublicKey(pub [u8; KEY_LEN]);

impl PublicKey {
    pub fn from_slice(bytes: &[u8]) -> BridgeResult<Self> {
        <[u8; KEY_LEN]>::try_from(bytes).map(Self).map_err(|_| {
            BridgeError::Invalid(format!(
                "public key must be {KEY_LEN} bytes, got {}",
                bytes.len()
            ))
        })
    }

    pub fn as_bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }

    pub fn to_hex(&self) -> String {
        HEXLOWER.encode(&self.0)
    }

    pub fn from_hex(s: &str) -> BridgeResult<Self> {
        let bytes = HEXLOWER
            .decode(s.trim().to_ascii_lowercase().as_bytes())
            .map_err(|e| BridgeError::Invalid(format!("public key is not hex: {e}")))?;
        Self::from_slice(&bytes)
    }

    /// Short form for humans comparing two screens.
    pub fn fingerprint(&self) -> String {
        let hex = self.to_hex();
        format!(
            "{}-{}-{}-{}",
            &hex[0..4],
            &hex[4..8],
            &hex[8..12],
            &hex[12..16]
        )
    }
}

impl fmt::Display for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({})", self.fingerprint())
    }
}

impl Serialize for PublicKey {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for PublicKey {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::from_hex(&s).map_err(serde::de::Error::custom)
    }
}

/// A private key. Zeroed on drop, never printed, never serialised.
#[derive(Clone)]
pub struct PrivateKey(Arc<zeroize::Zeroizing<Vec<u8>>>);

impl PrivateKey {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(Arc::new(zeroize::Zeroizing::new(bytes)))
    }

    pub(crate) fn expose(&self) -> &[u8] {
        self.0.as_slice()
    }
}

impl fmt::Debug for PrivateKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PrivateKey(<redacted>)")
    }
}

/// Where private keys are kept. Implementations must not write them anywhere a
/// backup of the database or of the configuration would pick them up.
pub trait KeyStore: Send + Sync {
    fn load(&self, reference: &str) -> BridgeResult<Option<Vec<u8>>>;
    fn store(&self, reference: &str, key: &[u8]) -> BridgeResult<()>;
    fn delete(&self, reference: &str) -> BridgeResult<()>;
}

/// In-memory key store for tests.
#[derive(Default)]
pub struct MemoryKeyStore {
    map: Mutex<HashMap<String, Vec<u8>>>,
}

impl MemoryKeyStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl KeyStore for MemoryKeyStore {
    fn load(&self, reference: &str) -> BridgeResult<Option<Vec<u8>>> {
        Ok(self.map.lock().get(reference).cloned())
    }
    fn store(&self, reference: &str, key: &[u8]) -> BridgeResult<()> {
        self.map.lock().insert(reference.to_string(), key.to_vec());
        Ok(())
    }
    fn delete(&self, reference: &str) -> BridgeResult<()> {
        self.map.lock().remove(reference);
        Ok(())
    }
}

/// OS credential store (Windows Credential Manager on Windows). Entries are
/// readable by any process of the same user: this protects against disk theft
/// and database leaks, not against local malware.
#[cfg(feature = "os-keystore")]
pub struct OsKeyStore {
    service: String,
}

#[cfg(feature = "os-keystore")]
impl OsKeyStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    fn entry(&self, reference: &str) -> BridgeResult<keyring::Entry> {
        keyring::Entry::new(&self.service, reference)
            .map_err(|e| BridgeError::KeyStore(e.to_string()))
    }
}

#[cfg(feature = "os-keystore")]
impl KeyStore for OsKeyStore {
    fn load(&self, reference: &str) -> BridgeResult<Option<Vec<u8>>> {
        match self.entry(reference)?.get_password() {
            Ok(hex) => HEXLOWER.decode(hex.as_bytes()).map(Some).map_err(|_| {
                BridgeError::KeyStore(format!("stored key {reference} is not valid hex"))
            }),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(BridgeError::KeyStore(e.to_string())),
        }
    }

    fn store(&self, reference: &str, key: &[u8]) -> BridgeResult<()> {
        let hex = zeroize::Zeroizing::new(HEXLOWER.encode(key));
        self.entry(reference)?
            .set_password(&hex)
            .map_err(|e| BridgeError::KeyStore(e.to_string()))
    }

    fn delete(&self, reference: &str) -> BridgeResult<()> {
        match self.entry(reference)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(BridgeError::KeyStore(e.to_string())),
        }
    }
}

/// This installation's identity, with the private key held in memory for the
/// lifetime of the process.
#[derive(Debug, Clone)]
pub struct DeviceIdentity {
    pub device_id: DeviceId,
    pub name: String,
    pub public_key: PublicKey,
    private_key: PrivateKey,
}

impl DeviceIdentity {
    /// Key-store reference of a device's private key.
    pub fn key_reference(device_id: DeviceId) -> String {
        format!("bridge-device:{device_id}")
    }

    /// Load the identity, creating it on first use.
    ///
    /// If the database knows the device but the key store no longer has its
    /// key, this fails rather than minting a new key: a silently changed key
    /// would look like an impostor to every paired peer.
    pub async fn load_or_create(
        db: &Db,
        keys: &dyn KeyStore,
        default_name: &str,
    ) -> BridgeResult<Self> {
        let row =
            sqlx::query("SELECT device_id, name, public_key FROM bridge_local_device WHERE id = 1")
                .fetch_optional(db.pool())
                .await?;
        if let Some(row) = row {
            let id: String = row.get("device_id");
            let device_id: DeviceId = id
                .parse()
                .map_err(|_| BridgeError::Invalid(format!("corrupt local device id {id:?}")))?;
            let public_key = PublicKey::from_hex(row.get::<String, _>("public_key").as_str())?;
            let private = keys.load(&Self::key_reference(device_id))?.ok_or_else(|| {
                BridgeError::KeyStore(format!(
                    "private key of device {device_id} is missing from the key store; restore it or reset the Bridge identity"
                ))
            })?;
            let private_key = PrivateKey::new(private);
            if crate::transport::noise::public_key_of(&private_key)? != public_key {
                return Err(BridgeError::KeyStore(format!(
                    "private key of device {device_id} does not match its recorded public key"
                )));
            }
            return Ok(Self {
                device_id,
                name: row.get("name"),
                public_key,
                private_key,
            });
        }

        let device_id = DeviceId::new();
        let (private_key, public_key) = crate::transport::noise::generate_keypair()?;
        // Key first: a row without a key is unusable, a key without a row is harmless.
        keys.store(&Self::key_reference(device_id), private_key.expose())?;
        sqlx::query("INSERT INTO bridge_local_device (id, device_id, name, public_key, created_at) VALUES (1, ?, ?, ?, ?)")
            .bind(device_id.to_string())
            .bind(default_name)
            .bind(public_key.to_hex())
            .bind(ts(aai_core::now()))
            .execute(db.pool())
            .await?;
        Ok(Self {
            device_id,
            name: default_name.to_string(),
            public_key,
            private_key,
        })
    }

    /// Throw the identity away, with every pairing made under it: to the
    /// other devices this installation is a stranger from here on. The way
    /// out when the private key is lost, e.g. after the database was moved to
    /// another computer. The caller closes hub and node first.
    pub async fn reset(db: &Db, keys: &dyn KeyStore) -> BridgeResult<()> {
        let mut tx = aai_storage::begin_write(db.pool()).await?;
        let id: Option<(String,)> =
            sqlx::query_as("SELECT device_id FROM bridge_local_device WHERE id = 1")
                .fetch_optional(&mut *tx)
                .await?;
        for table in ["bridge_held_leases", "bridge_peers", "bridge_local_device"] {
            sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM {table}")))
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        if let Some(device_id) = id.and_then(|(id,)| id.parse::<DeviceId>().ok()) {
            keys.delete(&Self::key_reference(device_id))?;
        }
        Ok(())
    }

    /// An identity that is not persisted anywhere. For tests and tools.
    pub fn ephemeral(name: &str) -> BridgeResult<Self> {
        let (private_key, public_key) = crate::transport::noise::generate_keypair()?;
        Ok(Self {
            device_id: DeviceId::new(),
            name: name.to_string(),
            public_key,
            private_key,
        })
    }

    pub fn private_key(&self) -> &PrivateKey {
        &self.private_key
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn identity_is_stable_and_the_private_key_is_not_in_the_database() {
        let db = Db::open_in_memory().await.unwrap();
        let keys = MemoryKeyStore::new();
        let a = DeviceIdentity::load_or_create(&db, &keys, "desk")
            .await
            .unwrap();
        let b = DeviceIdentity::load_or_create(&db, &keys, "other name")
            .await
            .unwrap();
        assert_eq!(a.device_id, b.device_id);
        assert_eq!(a.public_key, b.public_key);
        assert_eq!(b.name, "desk");

        let private_hex = HEXLOWER.encode(a.private_key().expose());
        let row = sqlx::query("SELECT device_id || name || public_key || created_at AS all_cols FROM bridge_local_device")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert!(!row.get::<String, _>("all_cols").contains(&private_hex));
        assert!(!format!("{a:?}").contains(&private_hex));
    }

    #[tokio::test]
    async fn a_missing_or_foreign_private_key_is_an_error_not_a_new_identity() {
        let db = Db::open_in_memory().await.unwrap();
        let keys = MemoryKeyStore::new();
        let a = DeviceIdentity::load_or_create(&db, &keys, "desk")
            .await
            .unwrap();
        let reference = DeviceIdentity::key_reference(a.device_id);

        let other = DeviceIdentity::ephemeral("x").unwrap();
        keys.store(&reference, other.private_key().expose())
            .unwrap();
        assert!(matches!(
            DeviceIdentity::load_or_create(&db, &keys, "desk").await,
            Err(BridgeError::KeyStore(_))
        ));

        keys.delete(&reference).unwrap();
        assert!(matches!(
            DeviceIdentity::load_or_create(&db, &keys, "desk").await,
            Err(BridgeError::KeyStore(_))
        ));
    }

    #[tokio::test]
    async fn after_a_reset_there_is_a_new_identity_and_no_pairing() {
        let db = Db::open_in_memory().await.unwrap();
        let keys = MemoryKeyStore::new();
        let old = DeviceIdentity::load_or_create(&db, &keys, "desk")
            .await
            .unwrap();
        sqlx::query("INSERT INTO bridge_peers (device_id, public_key, name, role, status, grants, paired_at) VALUES ('d', 'k', 'n', 'node', 'active', '{}', '')")
            .execute(db.pool())
            .await
            .unwrap();
        DeviceIdentity::reset(&db, &keys).await.unwrap();
        let reference = DeviceIdentity::key_reference(old.device_id);
        assert!(keys.load(&reference).unwrap().is_none());
        let (peers,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM bridge_peers")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(peers, 0);
        let new = DeviceIdentity::load_or_create(&db, &keys, "desk")
            .await
            .unwrap();
        assert_ne!(new.device_id, old.device_id);
        assert_ne!(new.public_key, old.public_key);
    }

    #[test]
    fn public_keys_roundtrip_and_reject_bad_input() {
        let id = DeviceIdentity::ephemeral("x").unwrap();
        let json = serde_json::to_string(&id.public_key).unwrap();
        assert_eq!(
            serde_json::from_str::<PublicKey>(&json).unwrap(),
            id.public_key
        );
        assert!(PublicKey::from_hex("abcd").is_err());
        assert!(PublicKey::from_hex("zz").is_err());
    }
}
