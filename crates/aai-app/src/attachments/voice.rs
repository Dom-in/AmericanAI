//! Voice messages: the recording stays with the message for the people here
//! to listen to. Nobody else gets it. The model reads what was said in it,
//! as the text of the message.

use super::content::AttachmentKind;
use super::{Attachment, AttachmentId, AttachmentTarget, MessageAttachment, Refusal, person};
use crate::AppCore;
use crate::voice::{ListenId, Listened, SpeakId, VoiceProblem};
use aai_core::id::{EmployeeId, MessageId};
use aai_core::{CoreError, CoreResult};
use aai_security::Actor;
use aai_voice::audio::RATE;
use aai_voice::mouth::Sound;
use serde::Serialize;

const HEADER: usize = 44;

/// A recording that just ended.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecordedVoice {
    #[serde(flatten)]
    pub listened: Listened,
    /// Kept until the message is sent. Missing when nobody spoke or it could not be kept.
    pub recording: Option<Attachment>,
    /// Why it could not be kept.
    pub refusal: Option<Refusal>,
}

/// A recording on a message to an employee.
pub type VoiceRecording = MessageAttachment;

impl AppCore {
    /// Close the microphone, write down what was said, and keep the sound.
    pub async fn voice_message_finish(
        &self,
        actor: &Actor,
        id: ListenId,
    ) -> CoreResult<Result<RecordedVoice, VoiceProblem>> {
        let by = person(actor)?;
        let (listened, sound, writing) = match self.voice.finish_with_sound(id).await {
            Ok(done) => done,
            Err(problem) => return Ok(Err(problem)),
        };
        let mut recorded = RecordedVoice {
            listened,
            recording: None,
            refusal: None,
        };
        if recorded.listened.heard != crate::voice::Heard::Nothing {
            let wav = wav(&sound);
            let attachment = Attachment {
                id: AttachmentId::new(),
                name: "voice-message.wav".into(),
                kind: AttachmentKind::Voice,
                media_type: "audio/wav".into(),
                size_bytes: wav.len() as u64,
                created_at: aai_core::now(),
            };
            recorded.refusal = self.attachments.add(&attachment, &wav, by).await?;
            if writing.is_cancelled() {
                self.attachments.remove_staged(attachment.id, by).await?;
                return Ok(Err(VoiceProblem::Stopped));
            }
            if recorded.refusal.is_none() {
                recorded.recording = Some(attachment);
            }
        }
        Ok(Ok(recorded))
    }

    /// Put a recording on the message to an employee it was made for, which
    /// `actor` has just sent. The message itself is complete without it.
    pub async fn voice_message_attach(
        &self,
        actor: &Actor,
        message: MessageId,
        id: AttachmentId,
    ) -> CoreResult<()> {
        let by = person(actor)?;
        let me = crate::team_chat::speaker(actor)?;
        let sent = self.comms.get_message(message, me).await?;
        if sent.author != me {
            return Err(CoreError::PermissionDenied(
                "a recording belongs to your own message".into(),
            ));
        }
        if self.attachments.link_voice(id, message, by).await? {
            Ok(())
        } else {
            Err(CoreError::Conflict(
                "this recording is not waiting to be sent".into(),
            ))
        }
    }

    /// The recordings in the conversation with an employee.
    pub async fn voice_messages(
        &self,
        actor: &Actor,
        employee: EmployeeId,
    ) -> CoreResult<Vec<VoiceRecording>> {
        let Some(channel) = self.team_chat_channel(actor, employee).await? else {
            return Ok(Vec::new());
        };
        let stored = self
            .attachments
            .voice_of_channel(&channel.to_string())
            .await?;
        Ok(stored
            .into_iter()
            .filter_map(|s| {
                let Some(AttachmentTarget::EmployeeMessage(message_id)) = s.target else {
                    return None;
                };
                Some(MessageAttachment {
                    message_id,
                    attachment: s.attachment,
                })
            })
            .collect())
    }

    /// A recording this person may listen to and delete: of a message they can read, or
    /// their own that is not sent yet.
    async fn voice_message_of(&self, actor: &Actor, id: AttachmentId) -> CoreResult<()> {
        let by = person(actor)?;
        let stored = self.attachments.get(id).await?;
        let missing = || CoreError::not_found("recording", id);
        if stored.attachment.kind != AttachmentKind::Voice {
            return Err(missing());
        }
        match stored.target {
            None if stored.added_by != by.to_string() => Err(missing()),
            Some(AttachmentTarget::EmployeeMessage(message)) => {
                let me = crate::team_chat::speaker(actor)?;
                self.comms.get_message(message, me).await?;
                Ok(())
            }
            None | Some(AttachmentTarget::ConversationMessage(_)) => Ok(()),
        }
    }

    /// Delete only the recording. Its message stays, with its words.
    pub async fn voice_message_remove(&self, actor: &Actor, id: AttachmentId) -> CoreResult<()> {
        self.voice_message_of(actor, id).await?;
        self.attachments.remove_voice(id).await
    }

    /// Play a recording on the loudspeaker, from `from_ms` on.
    pub async fn voice_message_play(
        &self,
        actor: &Actor,
        id: AttachmentId,
        from_ms: u64,
    ) -> CoreResult<Result<SpeakId, VoiceProblem>> {
        self.voice_message_of(actor, id).await?;
        let missing = || CoreError::not_found("recording", id);
        if self.is_stopped() {
            return Ok(Err(VoiceProblem::Stopped));
        }
        let bytes = self.attachments.bytes(id).await?.ok_or_else(missing)?;
        let sound = samples(&bytes, from_ms).ok_or_else(missing)?;
        let played = self.voice.play(Sound {
            rate: RATE,
            samples: sound,
        });
        if self.is_stopped() {
            self.voice.stop_all();
            return Ok(Err(VoiceProblem::Stopped));
        }
        Ok(played)
    }
}

/// 16-bit mono at [`RATE`], in the one form this module writes.
fn wav(sound: &[f32]) -> Vec<u8> {
    let size = (sound.len() * 2) as u32;
    let mut out = Vec::with_capacity(HEADER + sound.len() * 2);
    out.extend(b"RIFF");
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16_u32.to_le_bytes());
    out.extend([1, 0, 1, 0]);
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend([2, 0, 16, 0]);
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    for s in sound {
        out.extend(((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    out
}

fn samples(wav: &[u8], from_ms: u64) -> Option<Vec<f32>> {
    let (header, sound) = wav.split_at_checked(HEADER)?;
    if !header.starts_with(b"RIFF") {
        return None;
    }
    let skip = usize::try_from(from_ms.saturating_mul(u64::from(RATE)) / 1000).ok()?;
    Some(
        sound
            .as_chunks::<2>()
            .0
            .iter()
            .skip(skip)
            .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32767.0)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_is_read_back_from_any_moment() {
        let sound: Vec<f32> = (0..RATE)
            .map(|i| if i < RATE / 2 { 0.5 } else { -1.0 })
            .collect();
        let file = wav(&sound);
        assert_eq!(file.len(), 44 + 32_000);
        let whole = samples(&file, 0).unwrap();
        assert!((whole[0] - 0.5).abs() < 1e-3 && whole.len() == RATE as usize);
        let half = samples(&file, 500).unwrap();
        assert_eq!((half.len(), half[0]), (RATE as usize / 2, -1.0));
        assert!(samples(&file, u64::MAX).unwrap().is_empty());
        assert_eq!(samples(b"RIFF", 0), None);
    }
}
