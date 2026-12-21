//! ONNX Runtime: loading the library and the models.

use crate::packs::{PackId, RUNTIME_DLL};
use ort::environment::Environment;
use ort::session::Session;
use std::path::Path;

/// Models use at most this many threads, so the rest of the computer stays usable.
const MOST_THREADS: usize = 4;

/// Load the downloaded library, after checking once more that it is the one we know.
pub fn load_library(folder: &Path) -> Result<Environment, String> {
    let path = folder.join(RUNTIME_DLL);
    let wanted = PackId::Hearing
        .pack()
        .files()
        .find(|f| f.path == RUNTIME_DLL)
        .map(|f| f.kept().1);
    let found = crate::store::sha256_of(&path)
        .map_err(|e| format!("the speech library cannot be read: {e}"))?;
    if wanted != Some(found.as_str()) {
        return Err("the speech library is not the file that was downloaded".into());
    }
    ort::init_from(&path)
        .map_err(|e| format!("the speech library cannot be loaded: {e}"))?
        .with_name("aai-voice")
        .with_telemetry(false)
        .build()
        .map_err(|e| format!("the speech library cannot be started: {e}"))
}

pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, MOST_THREADS))
}

pub fn model(library: &Environment, path: &Path, threads: usize) -> Result<Session, String> {
    let options = || -> ort::Result<_> {
        Ok(Session::builder(library)?
            .with_intra_threads(threads)?
            .with_inter_threads(1)?
            // Without this, the 8-bit speech model writes nonsense on processors
            // that have AVX2 but not VNNI (word error rate 99% instead of 8% on
            // an AMD Ryzen 7 5700X): 16-bit sums overflow silently.
            .with_config_entry("session.x64quantprecision", "1")?
            .with_intra_op_spinning(false)?)
    };
    let mut builder = options().map_err(|e| e.to_string())?;
    builder
        .commit_from_file(path)
        .map_err(|e| format!("{} cannot be loaded: {e}", path.display()))
}
