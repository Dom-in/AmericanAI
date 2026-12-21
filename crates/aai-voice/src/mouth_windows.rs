//! The voices of Windows itself (Settings, Time and language, Speech).

use super::{Line, Mouth, Sound, WindowsVoice};
use crate::VoiceProblem;
use futures::future::BoxFuture;
use windows::Media::SpeechSynthesis::{SpeechSynthesizer, VoiceGender, VoiceInformation};
use windows::Storage::Streams::DataReader;
use windows::core::{HSTRING, Result};

pub struct WindowsMouth;

impl Mouth for WindowsMouth {
    fn say<'a>(
        &'a mut self,
        line: &'a Line,
    ) -> BoxFuture<'a, std::result::Result<Sound, VoiceProblem>> {
        let line = line.clone();
        Box::pin(async move {
            let wav = tokio::task::spawn_blocking(move || speak(&line))
                .await
                .map_err(|e| crate::failed(e.to_string()))?
                .map_err(|e| crate::failed(e.message()))?;
            read_wav(&wav)
                .ok_or_else(|| crate::failed("Windows made an unknown sound format".into()))
        })
    }
}

fn speak(line: &Line) -> Result<Vec<u8>> {
    let mouth = SpeechSynthesizer::new()?;
    for voice in SpeechSynthesizer::AllVoices()? {
        if voice.Id()? == line.voice.as_str() {
            mouth.SetVoice(&voice)?;
        }
    }
    mouth
        .Options()?
        .SetSpeakingRate(f64::from(line.speed.clamp(0.5, 3.0)))?;
    let sound = mouth
        .SynthesizeTextToStreamAsync(&HSTRING::from(&line.text))?
        .join()?;
    let size = u32::try_from(sound.Size()?).unwrap_or(u32::MAX);
    let reader = DataReader::CreateDataReader(&sound.GetInputStreamAt(0)?)?;
    let size = reader.LoadAsync(size)?.join()?;
    let mut wav = vec![0; size as usize];
    reader.ReadBytes(&mut wav)?;
    mouth.Close()?;
    Ok(wav)
}

pub fn voices() -> Vec<WindowsVoice> {
    let one = |v: VoiceInformation| -> Result<WindowsVoice> {
        Ok(WindowsVoice {
            id: v.Id()?.to_string(),
            name: v.DisplayName()?.to_string(),
            language: v.Language()?.to_string(),
            female: v.Gender()? == VoiceGender::Female,
        })
    };
    match SpeechSynthesizer::AllVoices() {
        Ok(all) => all.into_iter().filter_map(|v| one(v).ok()).collect(),
        Err(e) => {
            tracing::warn!(error = %e, "the voices of Windows could not be listed");
            Vec::new()
        }
    }
}

/// 16-bit samples from a WAV file; several channels become one.
fn read_wav(wav: &[u8]) -> Option<Sound> {
    let (riff, mut rest) = wav.split_at_checked(12)?;
    if &riff[..4] != b"RIFF" || &riff[8..] != b"WAVE" {
        return None;
    }
    let mut format = None;
    while let Some((head, body)) = rest.split_at_checked(8) {
        let size = u32::from_le_bytes(head[4..].try_into().ok()?) as usize;
        let chunk = &body[..size.min(body.len())];
        let two = |at: usize| Some(u16::from_le_bytes(chunk.get(at..at + 2)?.try_into().ok()?));
        match &head[..4] {
            b"fmt " => {
                let rate = u32::from_le_bytes(chunk.get(4..8)?.try_into().ok()?);
                if two(14)? != 16 {
                    return None;
                }
                format = Some((usize::from(two(2)?).max(1), rate));
            }
            b"data" => {
                let (channels, rate) = format?;
                let samples = chunk
                    .chunks_exact(2 * channels)
                    .map(|frame| {
                        let all = frame.as_chunks::<2>().0.iter();
                        all.map(|s| f32::from(i16::from_le_bytes([s[0], s[1]])))
                            .sum::<f32>()
                            / (32768.0 * channels as f32)
                    })
                    .collect();
                return Some(Sound { rate, samples });
            }
            _ => {}
        }
        rest = body.get(size + size % 2..)?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wav_file_is_read() {
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0\x80\x3e\0\0\0\0\0\0\x04\0\x10\0LIST\x01\0\0\0x\0data\x08\0\0\0".to_vec();
        for s in [16384_i16, 0, -32768, -32768] {
            wav.extend(s.to_le_bytes());
        }
        let sound = read_wav(&wav).unwrap();
        assert_eq!((sound.rate, sound.samples), (16_000, vec![0.25, -1.0]));
        assert_eq!(read_wav(b"RIFF"), None);
        assert_eq!(read_wav(&wav[..40]), None);
    }
}
