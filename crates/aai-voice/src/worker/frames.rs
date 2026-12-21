//! What goes through the pipes: two lengths, a small JSON header, raw data.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

const MAX_HEADER: usize = 1 << 20;
/// Over 15 minutes of sound at 16 kHz.
const MAX_DATA: usize = 64 << 20;

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Request {
    /// Data: 16 kHz mono samples.
    Transcribe,
    /// Data: the next 16 kHz mono samples of a microphone that stays open.
    Watch,
    /// No data. `text` is ready to be read out: no signs, no long numbers.
    Say {
        text: String,
        language: String,
        voice: String,
        speed: f32,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Answer {
    Ready,
    /// `None`: nobody spoke.
    Text {
        text: Option<String>,
    },
    /// Data: mono samples at this rate.
    Sound {
        rate: u32,
    },
    /// For every 32 ms, how likely it holds speech.
    Speech {
        likely: Vec<f32>,
    },
    Failed {
        message: String,
    },
}

pub fn lengths(bytes: [u8; 8]) -> io::Result<(usize, usize)> {
    let [a, b, c, d, e, f, g, h] = bytes;
    let header = u32::from_le_bytes([a, b, c, d]) as usize;
    let data = u32::from_le_bytes([e, f, g, h]) as usize;
    if header > MAX_HEADER || data > MAX_DATA {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a frame is too long",
        ));
    }
    Ok((header, data))
}

pub fn encode(header: &impl Serialize, data: &[u8]) -> io::Result<Vec<u8>> {
    let header = serde_json::to_vec(header)?;
    let mut out = Vec::with_capacity(8 + header.len() + data.len());
    for part in [&header[..], data] {
        let len = u32::try_from(part.len()).map_err(io::Error::other)?;
        out.extend_from_slice(&len.to_le_bytes());
    }
    lengths(out[..8].try_into().map_err(io::Error::other)?)?;
    out.extend_from_slice(&header);
    out.extend_from_slice(data);
    Ok(out)
}

pub fn write_frame(to: &mut impl Write, header: &impl Serialize, data: &[u8]) -> io::Result<()> {
    to.write_all(&encode(header, data)?)
}

/// `None` when the other side closed the pipe.
pub fn read_frame<H: DeserializeOwned>(from: &mut impl Read) -> io::Result<Option<(H, Vec<u8>)>> {
    let mut start = [0; 8];
    match from.read_exact(&mut start) {
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        other => other?,
    }
    let (header, data) = lengths(start)?;
    let mut bytes = vec![0; header];
    from.read_exact(&mut bytes)?;
    let header = serde_json::from_slice(&bytes)?;
    let mut bytes = vec![0; data];
    from.read_exact(&mut bytes)?;
    Ok(Some((header, bytes)))
}

pub fn bytes(samples: &[f32]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

pub fn samples(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_arrives_as_it_was_sent_and_a_silly_length_is_refused() {
        let sound = [0.5_f32, -1.0, 0.0];
        let frame = encode(&Request::Transcribe, &bytes(&sound)).unwrap();
        let (_, data) = read_frame::<Request>(&mut &frame[..]).unwrap().unwrap();
        assert_eq!(samples(&data), sound);
        assert!(read_frame::<Request>(&mut &[][..]).unwrap().is_none());
        assert!(read_frame::<Request>(&mut &[255; 8][..]).is_err());
        // Cut off in the middle.
        assert!(read_frame::<Request>(&mut &frame[..12]).is_err());
    }
}
