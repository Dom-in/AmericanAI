//! The voices that can read an answer out.

use crate::VoiceProblem;
use crate::worker::{Task, VOICES, Worker};
use futures::future::BoxFuture;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Something to say, as plain words.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub text: String,
    /// "pl", "en", ...
    pub language: String,
    /// The voice's name within its family.
    pub voice: String,
    /// 1 is the voice's own speed.
    pub speed: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sound {
    pub rate: u32,
    pub samples: Vec<f32>,
}

/// Turns lines into sound, one at a time.
pub trait Mouth: Send {
    fn say<'a>(&'a mut self, line: &'a Line) -> BoxFuture<'a, Result<Sound, VoiceProblem>>;
}

/// Starts a [`Mouth`]. Tests have their own.
pub trait OpenMouth: Send + Sync {
    fn open(
        &self,
        family: Family,
        folder: PathBuf,
    ) -> BoxFuture<'_, Result<Box<dyn Mouth>, VoiceProblem>>;
    /// The voices of Windows. Slow the first time.
    fn windows_voices(&self) -> Vec<WindowsVoice>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    /// Sound like people; downloaded; every language of the app.
    Natural,
    /// Part of Windows; each speaks one language.
    Windows,
}

/// Languages the natural voices speak.
pub const NATURAL: [&str; 31] = [
    "ar", "bg", "cs", "da", "de", "el", "en", "es", "et", "fi", "fr", "hi", "hr", "hu", "id", "it",
    "ja", "ko", "lt", "lv", "nl", "pl", "pt", "ro", "ru", "sk", "sl", "sv", "tr", "uk", "vi",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WindowsVoice {
    /// Windows' own name for it.
    pub id: String,
    /// "Microsoft Paulina"
    pub name: String,
    /// "pl-PL"
    pub language: String,
    pub female: bool,
}

/// Which voice the owner chose: "natural:F1" or "windows:<id>".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub family: Family,
    pub voice: String,
}

impl Choice {
    pub fn parse(text: &str) -> Option<Self> {
        let (family, voice) = text.split_once(':')?;
        let family = match family {
            "natural" if VOICES.contains(&voice) => Family::Natural,
            "windows" if voice.len() <= 512 => Family::Windows,
            _ => return None,
        };
        Some(Self {
            family,
            voice: voice.into(),
        })
    }

    /// Who reads text in this language: the chosen voice, or the nearest one that speaks it.
    pub fn for_language(
        &self,
        language: &str,
        natural_ready: bool,
        windows: &[WindowsVoice],
    ) -> Result<(Family, String), VoiceProblem> {
        let speaks = |v: &&WindowsVoice| {
            v.language.split('-').next().is_some_and(|l| {
                l.eq_ignore_ascii_case(language) || (l == "nb" && language == "no")
            })
        };
        let natural = natural_ready && NATURAL.contains(&language);
        if self.family == Family::Natural && natural {
            return Ok((Family::Natural, self.voice.clone()));
        }
        let chosen = windows.iter().find(|v| v.id == self.voice);
        let same = windows
            .iter()
            .filter(speaks)
            .find(|v| chosen.is_none_or(|c| c.female == v.female));
        if let Some(voice) = chosen
            .filter(speaks)
            .or(same)
            .or_else(|| windows.iter().find(speaks))
        {
            return Ok((Family::Windows, voice.id.clone()));
        }
        if natural {
            return Ok((Family::Natural, VOICES[0].into()));
        }
        Err(VoiceProblem::NoVoiceForLanguage)
    }
}

/// The real voices.
pub struct RealMouths {
    /// This program, which also runs the speech models.
    pub program: PathBuf,
}

impl OpenMouth for RealMouths {
    fn open(
        &self,
        family: Family,
        folder: PathBuf,
    ) -> BoxFuture<'_, Result<Box<dyn Mouth>, VoiceProblem>> {
        Box::pin(async move {
            Ok(match family {
                Family::Natural => Box::new(natural(&self.program, &folder).await?),
                Family::Windows => Box::new(system::WindowsMouth) as Box<dyn Mouth>,
            })
        })
    }

    fn windows_voices(&self) -> Vec<WindowsVoice> {
        system::voices()
    }
}

async fn natural(program: &Path, folder: &Path) -> Result<Worker, VoiceProblem> {
    Worker::start(program, Task::Speaking, folder)
        .await
        .map_err(crate::failed)
}

#[cfg(windows)]
#[path = "mouth_windows.rs"]
mod system;

#[cfg(not(windows))]
mod system {
    use super::*;
    pub struct WindowsMouth;
    impl Mouth for WindowsMouth {
        fn say<'a>(&'a mut self, _: &'a Line) -> BoxFuture<'a, Result<Sound, VoiceProblem>> {
            Box::pin(async { Err(VoiceProblem::NoVoiceForLanguage) })
        }
    }
    pub fn voices() -> Vec<WindowsVoice> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_voice_that_speaks_the_language_is_used() {
        let voice = |id: &str, language: &str, female| WindowsVoice {
            id: id.into(),
            name: id.into(),
            language: language.into(),
            female,
        };
        let windows = [
            voice("zira", "en-US", true),
            voice("adam", "pl-PL", false),
            voice("paulina", "pl-PL", true),
        ];
        let natural = Choice::parse("natural:M2").unwrap();
        let zira = Choice::parse("windows:zira").unwrap();
        let pick = |c: &Choice, l, ready| c.for_language(l, ready, &windows).map(|(_, v)| v);
        assert_eq!(pick(&natural, "pl", true).as_deref(), Ok("M2"));
        assert_eq!(pick(&natural, "pl", false).as_deref(), Ok("adam"));
        assert_eq!(pick(&zira, "en", true).as_deref(), Ok("zira"));
        assert_eq!(pick(&zira, "pl", true).as_deref(), Ok("paulina"));
        assert_eq!(pick(&zira, "de", true).as_deref(), Ok("F1"));
        assert_eq!(
            pick(&zira, "de", false),
            Err(VoiceProblem::NoVoiceForLanguage)
        );
        assert_eq!(
            pick(&natural, "zh", true),
            Err(VoiceProblem::NoVoiceForLanguage)
        );
        for wrong in ["natural:../F1", "natural:", "other:F1", "F1"] {
            assert_eq!(Choice::parse(wrong), None);
        }
    }
}
