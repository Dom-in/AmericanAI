//! The downloaded files: getting them, checking them, deleting them.

use crate::packs::{File, Pack, PackId};
use futures::StreamExt;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

/// A download that hears nothing for this long has failed.
const SILENCE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadProblem {
    NoNetwork,
    /// The address answered, but not with the file.
    NotAvailable,
    /// Not the file we know. It was thrown away.
    WrongFile,
    /// It could not be written, for example because the disk is full.
    NotSaved,
    Cancelled,
}

/// The folder `<data folder>/voice`.
#[derive(Debug, Clone)]
pub struct VoiceFiles {
    root: PathBuf,
    packs: Packs,
}

/// Which files a pack has. Always [`PackId::pack`], except in tests.
pub type Packs = fn(PackId) -> &'static Pack;

impl VoiceFiles {
    pub fn new(root: PathBuf, packs: Packs) -> Self {
        Self { root, packs }
    }

    pub fn pack(&self, id: PackId) -> &'static Pack {
        (self.packs)(id)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// All files are there with the right size. Their content was checked
    /// when they were downloaded; the worker checks the library it loads.
    pub fn ready(&self, pack: &Pack) -> bool {
        pack.files().all(|f| self.has(f))
    }

    fn has(&self, file: &File) -> bool {
        std::fs::metadata(self.root.join(file.path))
            .is_ok_and(|m| m.is_file() && m.len() == file.kept().0)
    }

    /// Bytes still to download.
    pub fn missing_bytes(&self, pack: &Pack) -> u64 {
        pack.files().filter(|f| !self.has(f)).map(|f| f.size).sum()
    }

    /// Download what is missing. `progress` gets the bytes that arrived so
    /// far. What was half downloaded before is continued.
    pub async fn download(
        &self,
        client: &reqwest::Client,
        pack: &Pack,
        cancel: &CancellationToken,
        progress: impl Fn(u64) + Send + Sync,
    ) -> Result<(), DownloadProblem> {
        let mut done = 0;
        for file in pack.files().filter(|f| !self.has(f)) {
            let work = self.one(client, file, |n| progress(done + n));
            tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(DownloadProblem::Cancelled),
                result = work => result?,
            }
            done += file.size;
        }
        Ok(())
    }

    async fn one(
        &self,
        client: &reqwest::Client,
        file: &File,
        progress: impl Fn(u64),
    ) -> Result<(), DownloadProblem> {
        let target = self.root.join(file.path);
        let part = target.with_added_extension("part");
        if let Some(folder) = target.parent() {
            tokio::fs::create_dir_all(folder).await.map_err(not_saved)?;
        }
        let mut have = tokio::fs::metadata(&part).await.map_or(0, |m| m.len());
        if have > file.size {
            tokio::fs::remove_file(&part).await.map_err(not_saved)?;
            have = 0;
        }
        if have < file.size {
            let mut request = client.get(file.url);
            if have > 0 {
                request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
            }
            let answer = request.send().await.map_err(no_network)?;
            let status = answer.status();
            // A server that ignores the range sends the file from its start.
            let append = have > 0 && status == reqwest::StatusCode::PARTIAL_CONTENT;
            if !append {
                have = 0;
            }
            if !status.is_success() {
                tracing::warn!(
                    status = status.as_u16(),
                    file = file.path,
                    "a voice file could not be downloaded"
                );
                return Err(DownloadProblem::NotAvailable);
            }
            let mut out = tokio::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .append(append)
                .truncate(!append)
                .open(&part)
                .await
                .map_err(not_saved)?;
            let mut body = answer.bytes_stream();
            loop {
                let next = tokio::time::timeout(SILENCE, body.next())
                    .await
                    .map_err(|_| DownloadProblem::NoNetwork)?;
                let Some(bytes) = next else { break };
                let bytes = bytes.map_err(no_network)?;
                have += bytes.len() as u64;
                if have > file.size {
                    drop(out);
                    let _ = tokio::fs::remove_file(&part).await;
                    return Err(DownloadProblem::WrongFile);
                }
                out.write_all(&bytes).await.map_err(not_saved)?;
                progress(have);
            }
            out.flush().await.map_err(not_saved)?;
            out.sync_all().await.map_err(not_saved)?;
            if have < file.size {
                // Ended early. The next try goes on from here.
                return Err(DownloadProblem::NoNetwork);
            }
        }
        progress(file.size);
        let wanted = Finish {
            part,
            target,
            sha256: file.sha256,
            member: file.member.as_ref().map(|m| (m.name, m.size, m.sha256)),
        };
        tokio::task::spawn_blocking(move || wanted.run())
            .await
            .map_err(|_| DownloadProblem::NotSaved)?
    }

    /// Delete a pack. Files another downloaded pack needs stay.
    pub async fn remove(&self, id: PackId) -> std::io::Result<()> {
        let needed: HashSet<&str> = PackId::ALL
            .iter()
            .filter(|other| **other != id && self.ready(self.pack(**other)))
            .flat_map(|other| self.pack(*other).files())
            .map(|f| f.path)
            .collect();
        for file in self.pack(id).files().filter(|f| !needed.contains(f.path)) {
            let path = self.root.join(file.path);
            for path in [path.with_added_extension("part"), path] {
                match tokio::fs::remove_file(&path).await {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

fn no_network(e: reqwest::Error) -> DownloadProblem {
    tracing::warn!(error = %e.without_url(), "a voice download was interrupted");
    DownloadProblem::NoNetwork
}

fn not_saved(e: std::io::Error) -> DownloadProblem {
    tracing::warn!(error = %e, "a voice file could not be saved");
    DownloadProblem::NotSaved
}

/// Check a finished download, unpack it if needed, and put it in place.
struct Finish {
    part: PathBuf,
    target: PathBuf,
    sha256: &'static str,
    member: Option<(&'static str, u64, &'static str)>,
}

impl Finish {
    fn run(self) -> Result<(), DownloadProblem> {
        let checked = self.check();
        if checked != Err(DownloadProblem::NotSaved) {
            let _ = std::fs::remove_file(&self.part);
        }
        checked
    }

    fn check(&self) -> Result<(), DownloadProblem> {
        if sha256_of(&self.part).map_err(not_saved)? != self.sha256 {
            return Err(DownloadProblem::WrongFile);
        }
        let Some((name, size, sha256)) = self.member else {
            return std::fs::rename(&self.part, &self.target).map_err(not_saved);
        };
        let archive = std::fs::File::open(&self.part).map_err(not_saved)?;
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(archive));
        for entry in archive.entries().map_err(not_saved)? {
            let entry = entry.map_err(|_| DownloadProblem::WrongFile)?;
            if entry.path_bytes().as_ref() != name.as_bytes() {
                continue;
            }
            let mut bytes = Vec::new();
            entry
                .take(size + 1)
                .read_to_end(&mut bytes)
                .map_err(not_saved)?;
            if hex(&Sha256::digest(&bytes)) != sha256 {
                return Err(DownloadProblem::WrongFile);
            }
            let unpacked = self.target.with_added_extension("new");
            std::fs::write(&unpacked, &bytes).map_err(not_saved)?;
            return std::fs::rename(&unpacked, &self.target).map_err(not_saved);
        }
        Err(DownloadProblem::WrongFile)
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

pub(crate) fn sha256_of(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            return Ok(hex(&hash.finalize()));
        }
        hash.update(&buffer[..n]);
    }
}
