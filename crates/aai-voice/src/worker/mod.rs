//! The worker process: loads the models and answers requests over its pipes,
//! one at a time, until its input closes.
//!
//! The models are several hundred megabytes and run in native code. In a
//! process of their own a crash cannot take the app down, the memory is given
//! back when nobody has spoken for a while, and Stop can end it at once. The
//! worker gets sound and returns text; it has no network use, no database and
//! none of the app's secrets.

mod client;
mod engine;
mod frames;
mod hearing;
mod speech;

pub use client::{Ears, OpenEars, Worker, WorkerEars};

use frames::{Answer, Request, read_frame, write_frame};
use std::io::Write as _;
use std::path::PathBuf;

/// First argument that turns the app into the worker.
pub const ARGUMENT: &str = "--voice-worker";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    Hearing,
}

impl Task {
    fn name(self) -> &'static str {
        match self {
            Self::Hearing => "hearing",
        }
    }
}

/// Call first in `main`. Returns true when this process was a worker and is done.
pub fn run_if_asked() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_none_or(|a| a != ARGUMENT) {
        return false;
    }
    let (task, folder) = (args.next(), args.next().map(PathBuf::from));
    let Some(folder) = folder else { return true };
    if task.is_some_and(|t| t == Task::Hearing.name())
        && let Err(e) = serve(&folder)
    {
        eprintln!("voice worker: {e}");
        std::process::exit(1);
    }
    true
}

fn serve(folder: &std::path::Path) -> Result<(), String> {
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let mut answer = |a: &Answer, data: &[u8]| -> std::io::Result<()> {
        write_frame(&mut output, a, data)?;
        output.flush()
    };
    let loaded =
        engine::load_library(folder).and_then(|library| hearing::Hearing::load(&library, folder));
    let mut hearing = match loaded {
        Ok(h) => h,
        Err(e) => {
            let _ = answer(&Answer::Failed { message: e.clone() }, &[]);
            return Err(e);
        }
    };
    answer(&Answer::Ready, &[]).map_err(|e| e.to_string())?;
    while let Some((request, data)) =
        read_frame::<Request>(&mut input).map_err(|e| e.to_string())?
    {
        let result = match request {
            Request::Transcribe => hearing
                .transcribe(&frames::samples(&data))
                .map(|text| Answer::Text { text }),
        };
        let reply = result.unwrap_or_else(|message| Answer::Failed { message });
        answer(&reply, &[]).map_err(|e| e.to_string())?;
    }
    Ok(())
}
