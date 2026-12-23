//! Signed self-update through the official `tauri-plugin-updater`.
//!
//! The webview never talks to the plugin directly (the capability file grants
//! no `updater:` permission). It goes through the four `update_*` commands in
//! `commands/updates.rs`, which call into this module.
//!
//! Trust model:
//! - The update endpoint and the minisign public key come from
//!   `plugins.updater` in `tauri.conf.json`, fixed at build time. Nothing at
//!   run time can change them.
//! - Both ship empty. Until the owner sets them, every command reports
//!   "Updates are not configured" and nothing is fetched.
//! - Every downloaded installer is verified against the public key (and the
//!   version the signature was made for, `requireSignedVersion`) before it is
//!   kept. A package that fails is discarded and reported as
//!   [`DownloadOutcome::SignatureRejected`], never installed.
//! - The endpoint names the repository Domin-Studio/RivoBot. Installs of 0.1.4 and
//!   older ask Dom-in/AmericanAI, its name before it became RivoBot and moved
//!   to the Domin-Studio organisation; GitHub forwards that address, so they
//!   still find new releases. Never reuse an old name for another repository.
//! - Installing needs an explicit second call after the download, so the UI can
//!   ask for the restart first. That call asks the release once more: a version
//!   withdrawn or replaced since the last check is not installed.

use crate::error::{ApiError, ApiResult};
use serde::Serialize;
use tauri::{AppHandle, Runtime};
use tauri_plugin_updater::{Error as UpdaterError, Update, UpdaterExt};
use tokio::sync::Mutex;

/// Shown when the build carries no endpoint or no public key.
pub const NOT_CONFIGURED: &str = "Updates are not configured for this build. Install new versions by hand from the installer you were given.";

/// What the build was configured with (`plugins.updater` in tauri.conf.json).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdaterSettings {
    pub endpoints: Vec<String>,
    pub pubkey: String,
}

impl UpdaterSettings {
    /// Reads `plugins.updater` from the app config. Missing fields read as empty.
    pub fn from_plugin_config(value: Option<&serde_json::Value>) -> Self {
        let endpoints = value
            .and_then(|v| v.get("endpoints"))
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|e| e.as_str())
                    .map(str::trim)
                    .filter(|e| !e.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let pubkey = value
            .and_then(|v| v.get("pubkey"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        Self { endpoints, pubkey }
    }

    /// Why updates cannot run, or `None` when they can.
    pub fn problem(&self) -> Option<String> {
        if self.endpoints.is_empty() || self.pubkey.is_empty() {
            return Some(NOT_CONFIGURED.to_string());
        }
        if !pubkey_looks_valid(&self.pubkey) {
            return Some(
                "The update public key in this build is not a valid minisign key, so updates are disabled.".to_string(),
            );
        }
        if let Some(bad) = self.endpoints.iter().find(|e| !e.starts_with("https://")) {
            return Some(format!(
                "The update address {bad} is not HTTPS, so updates are disabled."
            ));
        }
        None
    }

    /// Host names only: shown in Settings so the owner can see where updates come from.
    pub fn hosts(&self) -> Vec<String> {
        let mut hosts: Vec<String> = self
            .endpoints
            .iter()
            .filter_map(|e| tauri::Url::parse(e).ok())
            .filter_map(|u| u.host_str().map(str::to_string))
            .collect();
        hosts.dedup();
        hosts
    }
}

/// A Tauri updater public key is the base64 of a minisign public key file:
/// an "untrusted comment:" line, then the key line.
fn pubkey_looks_valid(pubkey: &str) -> bool {
    let Some(text) = base64_decode(pubkey).and_then(|raw| String::from_utf8(raw).ok()) else {
        return false;
    };
    let mut lines = text.lines();
    matches!(lines.next(), Some(l) if l.starts_with("untrusted comment:"))
        && matches!(lines.next(), Some(l) if l.trim().len() == 56)
}

/// Standard base64 with padding; `None` on any other input.
fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let input = input.trim().as_bytes();
    if input.is_empty() || !input.len().is_multiple_of(4) {
        return None;
    }
    let value = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::with_capacity(input.len() / 4 * 3);
    let chunks = input.len() / 4;
    for (i, chunk) in input.chunks(4).enumerate() {
        let pad = chunk.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && i + 1 != chunks) {
            return None;
        }
        let mut n: u32 = 0;
        for &c in &chunk[..4 - pad] {
            n = (n << 6) | value(c)?;
        }
        n <<= 6 * pad as u32;
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..3 - pad]);
    }
    Some(out)
}

/// The update found by the last check, and its verified package once downloaded.
#[derive(Default)]
pub struct UpdaterState {
    pending: Mutex<Option<Pending>>,
}

impl UpdaterState {
    /// The version found by the last check, if any (for the audit record).
    pub async fn pending_version(&self) -> Option<String> {
        self.pending
            .lock()
            .await
            .as_ref()
            .map(|p| p.update.version.clone())
    }
}

struct Pending {
    update: Update,
    /// Signature-verified installer bytes.
    bytes: Option<Vec<u8>>,
    /// The check at the last install click got no answer. Only then may the owner
    /// install without one.
    unconfirmed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateInfo {
    pub version: String,
    /// RFC 3339, when the release file gives one.
    pub date: Option<String>,
    /// Release notes as written in latest.json (`notes`), plain text or Markdown.
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateStatus {
    pub current_version: String,
    pub configured: bool,
    /// Why updates are off, in words for the owner. `None` when configured.
    pub not_configured_reason: Option<String>,
    pub endpoint_hosts: Vec<String>,
    /// Debug builds can check but never install.
    pub can_install: bool,
    /// The update found by the last check this session.
    pub available: Option<UpdateInfo>,
    /// The available update has been downloaded and its signature verified.
    pub downloaded: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckResult {
    pub current_version: String,
    /// `None`: this is the newest version the endpoint offers.
    pub update: Option<UpdateInfo>,
    /// That update was downloaded before this check and is still ready to install.
    pub downloaded: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DownloadOutcome {
    /// Downloaded and signature-verified; ready to install.
    Ready { version: String, size_bytes: u64 },
    /// The package did not match the signature for this build's public key.
    /// It was discarded; nothing was installed.
    SignatureRejected { version: String, detail: String },
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

/// `key` is the translation key (docs/i18n/ERROR_CODES.md §2.7); `message`
/// stays the English fallback.
fn api_error(code: &'static str, key: &'static str, message: impl Into<String>) -> ApiError {
    let message = message.into();
    tracing::warn!(code, key, %message, "update command rejected");
    ApiError::new(code, message).with_key(key)
}

/// The refusal for a build whose update settings cannot be used.
fn problem_error(settings: &UpdaterSettings, problem: String) -> ApiError {
    if settings.endpoints.is_empty() || settings.pubkey.is_empty() {
        api_error("invalid", "update.not_configured", problem)
    } else if !pubkey_looks_valid(&settings.pubkey) {
        api_error("invalid", "update.bad_public_key", problem)
    } else {
        let bad = settings
            .endpoints
            .iter()
            .find(|e| !e.starts_with("https://"))
            .cloned()
            .unwrap_or_default();
        api_error("invalid", "update.insecure_endpoint", problem).param("url", bad)
    }
}

fn info(update: &Update) -> UpdateInfo {
    UpdateInfo {
        version: update.version.clone(),
        // As written in latest.json (`pub_date`, RFC 3339).
        date: update
            .raw_json
            .get("pub_date")
            .and_then(|d| d.as_str())
            .map(str::to_string),
        notes: update.body.clone().filter(|b| !b.trim().is_empty()),
    }
}

/// Signature and signed-version failures, as opposed to network or I/O ones.
pub fn is_signature_error(e: &UpdaterError) -> bool {
    matches!(
        e,
        UpdaterError::Minisign(_)
            | UpdaterError::Base64(_)
            | UpdaterError::SignatureUtf8(_)
            | UpdaterError::MissingSignedVersion
            | UpdaterError::SignedVersionMismatch { .. }
    )
}

fn network_error(e: UpdaterError) -> ApiError {
    match e {
        UpdaterError::ReleaseNotFound => api_error(
            "provider",
            "update.release_not_found",
            "The update server did not return a valid release file (latest.json). If the releases are on a private GitHub repository, the app cannot read them; see the release guide.",
        ),
        UpdaterError::TargetNotFound(t) => api_error(
            "provider",
            "update.no_platform_entry",
            format!("The release file has no entry for this platform ({t})."),
        )
        .param("target", t),
        other => api_error(
            "provider",
            "update.check_failed",
            format!("Checking for updates failed: {other}"),
        ),
    }
}

pub fn settings<R: Runtime>(app: &AppHandle<R>) -> UpdaterSettings {
    // No address, no check: every command then says updates are not configured.
    if cfg!(feature = "test-profile") {
        return UpdaterSettings::from_plugin_config(None);
    }
    UpdaterSettings::from_plugin_config(app.config().plugins.0.get("updater"))
}

fn current_version<R: Runtime>(app: &AppHandle<R>) -> String {
    app.package_info().version.to_string()
}

pub async fn status<R: Runtime>(app: &AppHandle<R>, state: &UpdaterState) -> UpdateStatus {
    let settings = settings(app);
    let problem = settings.problem();
    let pending = state.pending.lock().await;
    UpdateStatus {
        current_version: current_version(app),
        configured: problem.is_none(),
        not_configured_reason: problem,
        endpoint_hosts: settings.hosts(),
        can_install: !cfg!(debug_assertions),
        available: pending.as_ref().map(|p| info(&p.update)),
        downloaded: pending.as_ref().is_some_and(|p| p.bytes.is_some()),
    }
}

/// Two releases (version, signature) are the same package. The signature covers the
/// file, so a package replaced under the same version number does not match.
fn same_package(before: (&str, &str), now: (&str, &str)) -> bool {
    before == now
}

/// The newest answer counts. A package already downloaded is kept only when the
/// release still offers exactly that one; anything else is downloaded again.
fn keep_offered(pending: &mut Option<Pending>, found: Option<Update>) {
    let before = pending.take();
    *pending = found.map(|update| Pending {
        bytes: before
            .filter(|p| {
                same_package(
                    (&p.update.version, &p.update.signature),
                    (&update.version, &update.signature),
                )
            })
            .and_then(|p| p.bytes),
        update,
        unconfirmed: false,
    });
}

/// How long the check at the install click may take.
const RECHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// What the release offers right now. A release without a package for this
/// system offers nothing; any other error means that nobody knows.
async fn offered_now<R: Runtime>(app: &AppHandle<R>) -> Result<Option<Update>, UpdaterError> {
    let updater = app.updater_builder().timeout(RECHECK_TIMEOUT).build()?;
    known_answer(updater.check().await).map(|found| {
        found.map(|mut update| {
            // The short limit is for this question, not for a later download.
            update.timeout = None;
            update
        })
    })
}

fn known_answer<U>(answer: Result<Option<U>, UpdaterError>) -> Result<Option<U>, UpdaterError> {
    match answer {
        Err(UpdaterError::TargetNotFound(_) | UpdaterError::TargetsNotFound(_)) => Ok(None),
        other => other,
    }
}

pub async fn check<R: Runtime>(app: &AppHandle<R>, state: &UpdaterState) -> ApiResult<CheckResult> {
    let config = settings(app);
    if let Some(problem) = config.problem() {
        return Err(problem_error(&config, problem));
    }
    let updater = app.updater().map_err(|e| {
        api_error(
            "internal",
            "update.start_failed",
            format!("The updater could not start: {e}"),
        )
    })?;
    let found = updater.check().await.map_err(network_error)?;
    let mut pending = state.pending.lock().await;
    keep_offered(&mut pending, found);
    let update = pending.as_ref().map(|p| info(&p.update));
    let downloaded = pending.as_ref().is_some_and(|p| p.bytes.is_some());
    tracing::info!(available = ?update.as_ref().map(|u| &u.version), "update check finished");
    Ok(CheckResult {
        current_version: current_version(app),
        update,
        downloaded,
    })
}

pub async fn download<R: Runtime>(
    app: &AppHandle<R>,
    state: &UpdaterState,
    mut on_progress: impl FnMut(DownloadProgress),
) -> ApiResult<DownloadOutcome> {
    let config = settings(app);
    if let Some(problem) = config.problem() {
        return Err(problem_error(&config, problem));
    }
    let update = state
        .pending
        .lock()
        .await
        .as_ref()
        .map(|p| p.update.clone())
        .ok_or_else(|| api_error("invalid", "update.check_first", "Check for updates first."))?;
    let mut downloaded: u64 = 0;
    let result = update
        .download(
            |chunk, total| {
                downloaded += chunk as u64;
                on_progress(DownloadProgress {
                    downloaded_bytes: downloaded,
                    total_bytes: total,
                });
            },
            || {},
        )
        .await;
    let mut pending = state.pending.lock().await;
    match result {
        Ok(bytes) => {
            let size_bytes = bytes.len() as u64;
            tracing::info!(version = %update.version, size_bytes, "update downloaded and its signature verified");
            match pending.as_mut() {
                Some(p)
                    if same_package(
                        (&p.update.version, &p.update.signature),
                        (&update.version, &update.signature),
                    ) =>
                {
                    p.bytes = Some(bytes)
                }
                _ => {
                    return Err(api_error(
                        "conflict",
                        "update.download_superseded",
                        "Another update check ran during the download. Download again.",
                    ));
                }
            }
            Ok(DownloadOutcome::Ready {
                version: update.version,
                size_bytes,
            })
        }
        Err(e) if is_signature_error(&e) => {
            tracing::error!(version = %update.version, error = %e, url = %update.download_url, "update rejected: signature verification failed");
            // Forget it: a later attempt must start from a fresh check.
            *pending = None;
            Ok(DownloadOutcome::SignatureRejected {
                version: update.version,
                detail: e.to_string(),
            })
        }
        Err(e) => Err(network_error(e)),
    }
}

/// Runs the verified installer. On Windows the plugin starts the NSIS
/// installer (passive mode, it restarts the app when done) and ends this
/// process, so on success this does not return.
///
/// The release is asked first whether it still offers this package. With no
/// answer (offline) nothing is installed and the download is kept; the owner may
/// then install it `without_check`, which counts only after such a refusal.
pub async fn install<R: Runtime>(
    app: &AppHandle<R>,
    state: &UpdaterState,
    without_check: bool,
    before_exit: impl std::future::Future<Output = ()>,
) -> ApiResult<()> {
    if cfg!(debug_assertions) {
        return Err(api_error(
            "invalid",
            "update.dev_build",
            "This is a development build; updates can be checked but not installed.",
        ));
    }
    let (update, bytes, unconfirmed) = {
        let pending = state.pending.lock().await;
        match pending.as_ref() {
            Some(Pending {
                update,
                bytes: Some(bytes),
                unconfirmed,
            }) => (update.clone(), bytes.clone(), *unconfirmed),
            _ => {
                return Err(api_error(
                    "invalid",
                    "update.download_first",
                    "Download the update first.",
                ));
            }
        }
    };
    // Verify again right before running anything; the bytes have been in memory meanwhile.
    if let Err(e) = update.verify(&bytes) {
        *state.pending.lock().await = None;
        return Err(api_error(
            "invalid",
            "update.signature_mismatch",
            format!("The downloaded update no longer matches its signature and was discarded: {e}"),
        ));
    }
    if without_check && unconfirmed {
        tracing::warn!(version = %update.version, "installing without a last check: the release could not be read");
    } else {
        confirm_offered(app, state, &update).await?;
    }
    tracing::warn!(from = %update.current_version, to = %update.version, "installing update; the app will close and restart");
    before_exit.await;
    update.install(bytes).map_err(|e| {
        api_error(
            "internal",
            "update.installer_failed",
            format!("The installer could not be started: {e}"),
        )
    })
}

/// Refuses when the release no longer offers `update`, or cannot be asked.
async fn confirm_offered<R: Runtime>(
    app: &AppHandle<R>,
    state: &UpdaterState,
    update: &Update,
) -> ApiResult<()> {
    let answer = offered_now(app).await;
    let mut pending = state.pending.lock().await;
    let found = match answer {
        Ok(found) => found,
        Err(e) => {
            if let Some(p) = pending.as_mut() {
                p.unconfirmed = true;
            }
            return Err(api_error(
                "provider",
                "update.recheck_failed",
                format!(
                    "The update server could not be asked whether this version is still offered, so nothing was installed: {e}"
                ),
            ));
        }
    };
    let offered = found.as_ref().map(|u| (&*u.version, &*u.signature));
    let refused = refusal((&update.version, &update.signature), offered);
    keep_offered(&mut pending, found);
    match refused {
        None => Ok(()),
        Some((key, message)) => Err(api_error("conflict", key, message)),
    }
}

/// Why a downloaded package may not be installed, given what is offered now.
fn refusal(
    downloaded: (&str, &str),
    offered: Option<(&str, &str)>,
) -> Option<(&'static str, &'static str)> {
    match offered {
        Some(now) if same_package(downloaded, now) => None,
        Some(_) => Some((
            "update.replaced",
            "Another package is offered now. Nothing was installed. Download it again.",
        )),
        None => Some((
            "update.withdrawn",
            "This version is no longer offered. Nothing was installed.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // A throwaway minisign public key in the format `tauri signer generate` writes
    // (base64 of the .pub file). Its private key was never kept.
    const SAMPLE_PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDc4MDFCQzhDOTUzNzZEOUUKUldTZWJUZVZqTHdCZUhvekxFT2JlVFUzR1RDRjVJTUUxblQweW91bzRPQ3BXVHFvR0gxaEtuZXMK";

    #[test]
    fn empty_config_reads_as_not_configured() {
        for v in [
            None,
            Some(json!({})),
            Some(json!({ "pubkey": "", "endpoints": [] })),
            Some(json!({ "pubkey": SAMPLE_PUBKEY, "endpoints": [] })),
            Some(json!({ "pubkey": "", "endpoints": ["https://example.com/latest.json"] })),
        ] {
            let s = UpdaterSettings::from_plugin_config(v.as_ref());
            assert_eq!(s.problem().as_deref(), Some(NOT_CONFIGURED), "{v:?}");
        }
    }

    #[test]
    fn a_real_key_and_https_endpoint_are_configured() {
        let v = json!({
            "pubkey": SAMPLE_PUBKEY,
            "endpoints": ["https://github.com/owner/releases/releases/latest/download/latest.json"]
        });
        let s = UpdaterSettings::from_plugin_config(Some(&v));
        assert_eq!(s.problem(), None);
        assert_eq!(s.hosts(), vec!["github.com".to_string()]);
    }

    #[test]
    fn a_placeholder_key_or_plain_http_disables_updates() {
        let bad_key =
            json!({ "pubkey": "REPLACE_ME", "endpoints": ["https://example.com/latest.json"] });
        assert!(
            UpdaterSettings::from_plugin_config(Some(&bad_key))
                .problem()
                .unwrap()
                .contains("not a valid minisign key")
        );
        let http =
            json!({ "pubkey": SAMPLE_PUBKEY, "endpoints": ["http://example.com/latest.json"] });
        assert!(
            UpdaterSettings::from_plugin_config(Some(&http))
                .problem()
                .unwrap()
                .contains("not HTTPS")
        );
    }

    #[test]
    fn refusals_carry_their_translation_keys() {
        let key_of = |v: serde_json::Value| {
            let s = UpdaterSettings::from_plugin_config(Some(&v));
            let e = problem_error(&s, s.problem().unwrap());
            (e.key.unwrap().into_owned(), e.params)
        };
        assert_eq!(key_of(json!({})).0, "update.not_configured");
        let bad_key =
            json!({ "pubkey": "REPLACE_ME", "endpoints": ["https://example.com/l.json"] });
        assert_eq!(key_of(bad_key).0, "update.bad_public_key");
        let http = json!({ "pubkey": SAMPLE_PUBKEY, "endpoints": ["http://example.com/l.json"] });
        let (key, params) = key_of(http);
        assert_eq!(key, "update.insecure_endpoint");
        assert_eq!(params["url"], "http://example.com/l.json");
        let target = network_error(UpdaterError::TargetNotFound("windows-x86_64".into()));
        assert_eq!(target.key.as_deref(), Some("update.no_platform_entry"));
        assert_eq!(target.params["target"], "windows-x86_64");
    }

    #[test]
    fn base64_decoding_matches_the_standard_alphabet() {
        assert_eq!(base64_decode("aGk=").unwrap(), b"hi");
        assert_eq!(base64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64_decode("YWJj").unwrap(), b"abc");
        assert!(base64_decode("a=bc").is_none());
        assert!(base64_decode("abc").is_none());
        assert!(base64_decode("").is_none());
    }

    #[test]
    fn a_download_is_kept_only_for_exactly_the_same_package() {
        assert!(same_package(("0.1.3", "sig-a"), ("0.1.3", "sig-a")));
        assert!(!same_package(("0.1.3", "sig-a"), ("0.1.4", "sig-a")));
        // Replaced under the same version number: must be downloaded and verified again.
        assert!(!same_package(("0.1.3", "sig-a"), ("0.1.3", "sig-b")));
    }

    #[test]
    fn only_the_package_still_offered_is_installed() {
        let mine = ("0.1.3", "sig-a");
        let key = |offered| refusal(mine, offered).map(|r| r.0);
        assert_eq!(key(Some(mine)), None);
        assert_eq!(key(None), Some("update.withdrawn"));
        assert_eq!(key(Some(("0.1.4", "sig-c"))), Some("update.replaced"));
        assert_eq!(key(Some(("0.1.3", "sig-b"))), Some("update.replaced"));
    }

    #[test]
    fn a_release_without_our_package_offers_nothing_and_no_answer_stays_unknown() {
        let none = |e| matches!(known_answer::<()>(Err(e)), Ok(None));
        assert!(none(UpdaterError::TargetNotFound("windows-x86_64".into())));
        assert!(!none(UpdaterError::Network("offline".into())));
        assert!(!none(UpdaterError::ReleaseNotFound));
        assert!(matches!(known_answer(Ok(Some(1))), Ok(Some(1))));
    }

    #[test]
    fn signature_failures_are_told_apart_from_network_ones() {
        assert!(is_signature_error(&UpdaterError::MissingSignedVersion));
        assert!(is_signature_error(&UpdaterError::SignedVersionMismatch {
            signed: "0.1.0".into(),
            announced: "0.2.0".into()
        }));
        assert!(!is_signature_error(&UpdaterError::ReleaseNotFound));
        assert!(!is_signature_error(&UpdaterError::Network("reset".into())));
    }

    /// The shipped configuration carries the owner's real key and an HTTPS
    /// endpoint, and must keep requiring the signed version.
    #[test]
    fn shipped_config_is_configured_and_strict() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let updater = &conf["plugins"]["updater"];
        assert_eq!(
            UpdaterSettings::from_plugin_config(Some(updater)).problem(),
            None
        );
        assert_eq!(updater["requireSignedVersion"], json!(true));
        assert_ne!(updater["dangerousInsecureTransportProtocol"], json!(true));
        assert_ne!(updater["dangerousAcceptInvalidCerts"], json!(true));
        assert_ne!(updater["dangerousAcceptInvalidHostnames"], json!(true));
        assert_ne!(updater["allowDowngrades"], json!(true));
        // Updater artifacts need the private key, so they are switched on only by the release build.
        assert_ne!(conf["bundle"]["createUpdaterArtifacts"], json!(true));
    }
}
