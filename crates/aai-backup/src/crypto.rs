//! Passphrase encryption of archives.
//!
//! This module contains no cryptography of its own. It drives the `age`
//! crate (the Rust implementation of the age v1 file format): the passphrase
//! is stretched with scrypt, the payload is encrypted and authenticated in
//! 64 KiB chunks with ChaCha20-Poly1305 (the STREAM construction, so
//! reordering, modification and truncation are all detected), and the header
//! is authenticated with an HMAC. An encrypted archive is a standard age
//! file: `age --decrypt backup.aaibak | tar -xz` recovers it without this
//! application.

use age::secrecy::SecretString;
use std::io::{BufRead, Write};

use crate::error::{BackupError, BackupResult};

/// First bytes of every age v1 file.
pub(crate) const AGE_MAGIC: &[u8] = b"age-encryption.org/v1";

/// scrypt work factor (`N = 2^18`, about 256 MiB and roughly a second) used
/// when writing. Fixed rather than tuned to the writing machine, so an
/// archive made on a fast computer still opens on a slow one.
const SCRYPT_LOG_N: u8 = 18;
/// Highest work factor accepted when reading (about 1 GiB of memory). Caps
/// what a hostile file can make this process spend before authentication.
const SCRYPT_MAX_LOG_N: u8 = 20;
/// Shortest passphrase accepted for *creating* an encrypted archive.
pub const MIN_PASSPHRASE_CHARS: usize = 8;

/// A user passphrase. Never logged, never stored, zeroized on drop.
#[derive(Clone)]
pub struct Passphrase {
    secret: SecretString,
    chars: usize,
    log_n: u8,
}

impl Passphrase {
    pub fn new(passphrase: impl Into<String>) -> Self {
        let s: String = passphrase.into();
        let chars = s.chars().count();
        Self {
            secret: SecretString::from(s),
            chars,
            log_n: SCRYPT_LOG_N,
        }
    }

    /// Lower the scrypt work factor so tests do not spend a second per
    /// operation. Never use outside tests: it weakens the passphrase's
    /// resistance to guessing.
    #[doc(hidden)]
    pub fn with_test_work_factor(mut self) -> Self {
        self.log_n = 10;
        self
    }

    pub(crate) fn require_strong_enough(&self) -> BackupResult<()> {
        if self.chars < MIN_PASSPHRASE_CHARS {
            return Err(BackupError::Invalid(format!(
                "the passphrase must have at least {MIN_PASSPHRASE_CHARS} characters"
            )));
        }
        Ok(())
    }
}

impl std::fmt::Debug for Passphrase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Passphrase(<redacted>)")
    }
}

/// Wrap `output` so that everything written is encrypted to `passphrase`.
/// The returned writer must be finished with `finish()`; dropping it without
/// that leaves a file that fails authentication (as it should).
pub(crate) fn encrypting_writer<W: Write>(
    output: W,
    passphrase: &Passphrase,
) -> BackupResult<age::stream::StreamWriter<W>> {
    passphrase.require_strong_enough()?;
    let mut recipient = age::scrypt::Recipient::new(passphrase.secret.clone());
    recipient.set_work_factor(passphrase.log_n);
    let encryptor =
        age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
            .map_err(|e| BackupError::Encryption(e.to_string()))?;
    encryptor
        .wrap_output(output)
        .map_err(|e| BackupError::io("write encryption header", e))
}

/// Open an age file with a passphrase. Header problems are reported here;
/// payload authentication failures surface as read errors from the returned
/// reader.
pub(crate) fn decrypting_reader<R: BufRead>(
    input: R,
    passphrase: &Passphrase,
) -> BackupResult<age::stream::StreamReader<R>> {
    let decryptor = age::Decryptor::new_buffered(input).map_err(map_decrypt_error)?;
    if !decryptor.is_scrypt() {
        return Err(BackupError::NotAnArchive(
            "the file is age-encrypted to a key, not to a passphrase".into(),
        ));
    }
    let mut identity = age::scrypt::Identity::new(passphrase.secret.clone());
    identity.set_max_work_factor(SCRYPT_MAX_LOG_N);
    decryptor
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(map_decrypt_error)
}

fn map_decrypt_error(e: age::DecryptError) -> BackupError {
    use age::DecryptError as E;
    match e {
        // The wrapped file key did not authenticate under the key derived
        // from this passphrase.
        E::DecryptionFailed | E::KeyDecryptionFailed | E::NoMatchingKeys => {
            BackupError::WrongPassphrase
        }
        E::InvalidMac => {
            BackupError::Tampered("the header's authentication code does not match".into())
        }
        E::InvalidHeader => BackupError::Tampered("the encryption header is malformed".into()),
        E::ExcessiveWork { required, .. } => BackupError::Encryption(format!(
            "the file demands scrypt work factor {required}, above the accepted maximum of {SCRYPT_MAX_LOG_N}"
        )),
        E::UnknownFormat => BackupError::NotAnArchive("unknown age format version".into()),
        E::Io(io) if io.kind() == std::io::ErrorKind::UnexpectedEof => {
            BackupError::Truncated("the encryption header is incomplete".into())
        }
        E::Io(io) => BackupError::io("read encryption header", io),
        other => BackupError::Encryption(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn encrypt(data: &[u8], pass: &str) -> Vec<u8> {
        let mut w =
            encrypting_writer(Vec::new(), &Passphrase::new(pass).with_test_work_factor()).unwrap();
        w.write_all(data).unwrap();
        w.finish().unwrap()
    }

    fn decrypt(bytes: &[u8], pass: &str) -> BackupResult<std::io::Result<Vec<u8>>> {
        let mut r = decrypting_reader(bytes, &Passphrase::new(pass))?;
        let mut out = Vec::new();
        Ok(r.read_to_end(&mut out).map(|_| out))
    }

    #[test]
    fn roundtrip_and_magic() {
        let data = vec![7u8; 200_000];
        let enc = encrypt(&data, "correct horse battery");
        assert!(enc.starts_with(AGE_MAGIC));
        assert!(
            !enc.windows(64).any(|w| w == &data[..64]),
            "plaintext must not appear"
        );
        assert_eq!(
            decrypt(&enc, "correct horse battery").unwrap().unwrap(),
            data
        );
    }

    #[test]
    fn wrong_passphrase_is_reported_before_any_plaintext() {
        let enc = encrypt(b"secret data", "correct horse battery");
        assert!(matches!(
            decrypt(&enc, "incorrect horse"),
            Err(BackupError::WrongPassphrase)
        ));
    }

    #[test]
    fn payload_modification_and_truncation_fail_authentication() {
        let data = vec![1u8; 150_000];
        let enc = encrypt(&data, "correct horse battery");
        let mut flipped = enc.clone();
        let at = flipped.len() - 1000;
        flipped[at] ^= 0x01;
        assert!(decrypt(&flipped, "correct horse battery").unwrap().is_err());
        let truncated = &enc[..enc.len() - 10];
        assert!(
            decrypt(truncated, "correct horse battery")
                .unwrap()
                .is_err()
        );
        let mut extended = enc.clone();
        extended.extend_from_slice(b"trailing");
        assert!(
            decrypt(&extended, "correct horse battery")
                .unwrap()
                .is_err()
        );
    }

    #[test]
    fn short_passphrases_cannot_create_archives() {
        assert!(matches!(
            encrypting_writer(Vec::new(), &Passphrase::new("short")),
            Err(BackupError::Invalid(_))
        ));
    }

    #[test]
    fn debug_output_never_contains_the_passphrase() {
        assert_eq!(
            format!("{:?}", Passphrase::new("hunter2hunter2")),
            "Passphrase(<redacted>)"
        );
    }
}
