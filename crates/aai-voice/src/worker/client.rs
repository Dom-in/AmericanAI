//! The app's side of the worker process.

use super::frames::{self, Answer, Request, encode};
use super::{ARGUMENT, Task};
use crate::VoiceProblem;
use crate::mouth::{Line, Mouth, Sound};
use futures::future::BoxFuture;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

/// Loading several hundred megabytes from a slow disk takes a while.
const LOAD_WITHIN: Duration = Duration::from_secs(120);
const ANSWER_WITHIN: Duration = Duration::from_secs(300);

/// Something that turns 16 kHz sound into text. `None`: nobody spoke.
pub trait Ears: Send {
    fn transcribe(&mut self, sound: Vec<f32>) -> BoxFuture<'_, Result<Option<String>, String>>;
    /// The next sound of a microphone that stays open: for every 512 samples,
    /// how likely they hold speech.
    fn watch(&mut self, sound: Vec<f32>) -> BoxFuture<'_, Result<Vec<f32>, String>>;
}

/// Starts [`Ears`]. Tests have their own.
pub trait OpenEars: Send + Sync {
    fn open(&self, folder: PathBuf) -> BoxFuture<'_, Result<Box<dyn Ears>, String>>;
}

/// The real ones: this program, started again as a worker.
pub struct WorkerEars {
    pub program: PathBuf,
}

impl OpenEars for WorkerEars {
    fn open(&self, folder: PathBuf) -> BoxFuture<'_, Result<Box<dyn Ears>, String>> {
        Box::pin(async move {
            let worker = Worker::start(&self.program, Task::Hearing, &folder).await?;
            Ok(Box::new(worker) as Box<dyn Ears>)
        })
    }
}

/// A running worker. Dropping it ends the process.
pub struct Worker {
    _process: Child,
    input: ChildStdin,
    output: ChildStdout,
}

impl Worker {
    /// Start `program` as a worker and wait until its models are loaded.
    pub async fn start(program: &Path, task: Task, folder: &Path) -> Result<Self, String> {
        let mut command = Command::new(program);
        command
            .arg(ARGUMENT)
            .arg(task.name())
            .arg(folder)
            .env_clear()
            // Windows needs it to load its own libraries.
            .envs(std::env::var_os("SystemRoot").map(|v| ("SystemRoot", v)))
            // The library we use cannot send anything; newer ones can, and this turns it off there.
            .env("ORT_DISABLE_TELEMETRY", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let mut process = command
            .spawn()
            .map_err(|e| format!("it could not be started: {e}"))?;
        let (Some(input), Some(output)) = (process.stdin.take(), process.stdout.take()) else {
            return Err("it has no pipes".into());
        };
        let mut worker = Self {
            _process: process,
            input,
            output,
        };
        match worker.answer(LOAD_WITHIN).await?.0 {
            Answer::Ready => Ok(worker),
            other => Err(unexpected(other)),
        }
    }

    async fn ask(&mut self, request: &Request, data: &[u8]) -> Result<(Answer, Vec<u8>), String> {
        let frame = encode(request, data).map_err(|e| e.to_string())?;
        self.input
            .write_all(&frame)
            .await
            .map_err(|e| e.to_string())?;
        self.input.flush().await.map_err(|e| e.to_string())?;
        self.answer(ANSWER_WITHIN).await
    }

    async fn answer(&mut self, within: Duration) -> Result<(Answer, Vec<u8>), String> {
        let read = async {
            let mut start = [0; 8];
            self.output.read_exact(&mut start).await?;
            let (header, data) = frames::lengths(start)?;
            let mut bytes = vec![0; header + data];
            self.output.read_exact(&mut bytes).await?;
            let data = bytes.split_off(header);
            Ok::<_, std::io::Error>((serde_json::from_slice(&bytes)?, data))
        };
        tokio::time::timeout(within, read)
            .await
            .map_err(|_| "it did not answer in time".to_string())?
            .map_err(|e| format!("it ended: {e}"))
    }
}

impl Ears for Worker {
    fn transcribe(&mut self, sound: Vec<f32>) -> BoxFuture<'_, Result<Option<String>, String>> {
        Box::pin(async move {
            match self
                .ask(&Request::Transcribe, &frames::bytes(&sound))
                .await?
                .0
            {
                Answer::Text { text } => Ok(text),
                other => Err(unexpected(other)),
            }
        })
    }

    fn watch(&mut self, sound: Vec<f32>) -> BoxFuture<'_, Result<Vec<f32>, String>> {
        Box::pin(async move {
            let steps = sound.len().div_ceil(crate::turns::STEP);
            match self.ask(&Request::Watch, &frames::bytes(&sound)).await?.0 {
                Answer::Speech { likely } if likely.len() == steps => Ok(likely),
                other => Err(unexpected(other)),
            }
        })
    }
}

impl Mouth for Worker {
    fn say<'a>(&'a mut self, line: &'a Line) -> BoxFuture<'a, Result<Sound, VoiceProblem>> {
        Box::pin(async move {
            let request = Request::Say {
                text: line.text.clone(),
                language: line.language.clone(),
                voice: line.voice.clone(),
                speed: line.speed,
            };
            match self.ask(&request, &[]).await.map_err(crate::failed)? {
                (Answer::Sound { rate }, data) => Ok(Sound {
                    rate,
                    samples: frames::samples(&data),
                }),
                (other, _) => Err(crate::failed(unexpected(other))),
            }
        })
    }
}

fn unexpected(answer: Answer) -> String {
    match answer {
        Answer::Failed { message } => message,
        _ => "it answered out of turn".into(),
    }
}
