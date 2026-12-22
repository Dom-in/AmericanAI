//! The worker process: loads the models and answers requests over its pipes,
//! one at a time, until its input closes.
//!
//! The models are several hundred megabytes and run in native code. In a
//! process of their own a crash cannot take the app down, the memory is given
//! back when nobody has spoken for a while, and Stop can end it at once. The
//! worker gets sound or text and returns the other; it has no network use, no database and
//! none of the app's secrets.

mod client;
mod engine;
mod frames;
mod hearing;
mod speaking;
mod speech;

pub use client::{Ears, OpenEars, Worker, WorkerEars};
pub use speaking::VOICES;

use frames::{Answer, Request, read_frame, write_frame};
use std::io::Write as _;
use std::path::PathBuf;

/// First argument that turns the app into the worker.
pub const ARGUMENT: &str = "--voice-worker";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    Hearing,
    Speaking,
}

impl Task {
    const ALL: [Self; 2] = [Self::Hearing, Self::Speaking];

    fn name(self) -> &'static str {
        match self {
            Self::Hearing => "hearing",
            Self::Speaking => "speaking",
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
    let task = Task::ALL
        .into_iter()
        .find(|t| task.as_ref().is_some_and(|name| name == t.name()));
    if let Some(task) = task
        && let Err(e) = serve(task, &folder)
    {
        eprintln!("voice worker: {e}");
        std::process::exit(1);
    }
    true
}

enum Models {
    Hearing(hearing::Hearing),
    Speaking(speaking::Speaking),
}

impl Models {
    fn load(task: Task, folder: &std::path::Path) -> Result<Self, String> {
        let library = engine::load_library(folder)?;
        Ok(match task {
            Task::Hearing => Self::Hearing(hearing::Hearing::load(&library, folder)?),
            Task::Speaking => Self::Speaking(speaking::Speaking::load(&library, folder)?),
        })
    }

    fn answer(&mut self, request: &Request, data: &[u8]) -> Result<(Answer, Vec<u8>), String> {
        match (self, request) {
            (Self::Hearing(ears), Request::Transcribe) => {
                let text = ears.transcribe(&frames::samples(data))?;
                Ok((Answer::Text { text }, Vec::new()))
            }
            (Self::Hearing(ears), Request::Watch) => {
                let likely = ears.watch(&frames::samples(data))?;
                Ok((Answer::Speech { likely }, Vec::new()))
            }
            (
                Self::Speaking(mouth),
                Request::Say {
                    text,
                    language,
                    voice,
                    speed,
                },
            ) => {
                let sound = mouth.say(text, language, voice, *speed)?;
                let rate = speaking::RATE;
                Ok((Answer::Sound { rate }, frames::bytes(&sound)))
            }
            _ => Err("this worker does something else".into()),
        }
    }
}

fn serve(task: Task, folder: &std::path::Path) -> Result<(), String> {
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let mut answer = |a: &Answer, data: &[u8]| -> std::io::Result<()> {
        write_frame(&mut output, a, data)?;
        output.flush()
    };
    let mut models = match Models::load(task, folder) {
        Ok(models) => models,
        Err(e) => {
            let _ = answer(&Answer::Failed { message: e.clone() }, &[]);
            return Err(e);
        }
    };
    answer(&Answer::Ready, &[]).map_err(|e| e.to_string())?;
    while let Some((request, data)) =
        read_frame::<Request>(&mut input).map_err(|e| e.to_string())?
    {
        let (reply, data) = models
            .answer(&request, &data)
            .unwrap_or_else(|message| (Answer::Failed { message }, Vec::new()));
        answer(&reply, &data).map_err(|e| e.to_string())?;
    }
    Ok(())
}
