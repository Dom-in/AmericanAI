//! What voice needs from the internet. Every address names one fixed version
//! and every file has a pinned SHA-256; anything else is refused.
//!
//! The licences were read on 2026-12-21. None of these files is part of the
//! app or its installer: the owner downloads them after seeing name, size,
//! source and licence.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackId {
    /// Speech to text.
    Hearing,
    /// Text to speech with natural voices.
    Speaking,
}

impl PackId {
    pub const ALL: &[Self] = &[Self::Hearing, Self::Speaking];

    pub fn pack(self) -> &'static Pack {
        match self {
            Self::Hearing => &HEARING,
            Self::Speaking => &SPEAKING,
        }
    }
}

/// A part of a pack that came from one place under one licence.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Source {
    pub name: &'static str,
    pub author: &'static str,
    pub licence: &'static str,
    pub licence_url: &'static str,
    pub page: &'static str,
    #[serde(skip)]
    pub files: &'static [File],
}

#[derive(Debug, PartialEq, Eq)]
pub struct Pack {
    pub id: PackId,
    pub sources: &'static [&'static Source],
}

#[derive(Debug, PartialEq, Eq)]
pub struct File {
    /// Where it is kept, below the voice folder.
    pub path: &'static str,
    pub url: &'static str,
    /// Bytes that are downloaded.
    pub size: u64,
    pub sha256: &'static str,
    /// The download is a `.tgz` and only this file of it is kept.
    pub member: Option<Member>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Member {
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

impl File {
    /// Size and SHA-256 of what ends up on the disk.
    pub fn kept(&self) -> (u64, &'static str) {
        match &self.member {
            Some(m) => (m.size, m.sha256),
            None => (self.size, self.sha256),
        }
    }
}

impl Pack {
    pub fn files(&self) -> impl Iterator<Item = &'static File> + use<> {
        self.sources.iter().flat_map(|s| s.files)
    }
    pub fn download_bytes(&self) -> u64 {
        self.files().map(|f| f.size).sum()
    }
}

pub const RUNTIME_DLL: &str = "runtime/onnxruntime.dll";

/// Microsoft's ONNX Runtime 1.28.2, as built by the sherpa-onnx project.
/// Chosen over Microsoft's own download on purpose: releases from 1.31 on
/// contain an uploader that reports usage to Microsoft over the network, and
/// theirs also needs the Visual C++ runtime, which a new Windows lacks. This
/// build has neither. (`tests/real.rs` checks that.)
pub static RUNTIME: Source = Source {
    name: "ONNX Runtime 1.28.2",
    author: "Microsoft, built by the sherpa-onnx project",
    licence: "MIT",
    licence_url: "https://github.com/microsoft/onnxruntime/blob/main/LICENSE",
    page: "https://www.npmjs.com/package/sherpa-onnx-win-x64/v/2.0.4",
    files: &[File {
        path: RUNTIME_DLL,
        url: "https://registry.npmjs.org/sherpa-onnx-win-x64/-/sherpa-onnx-win-x64-2.0.4.tgz",
        size: 9321134,
        sha256: "c06fd841b2b3c62b2c4f31b47a5262c4924d30872c2f4b6ba415f8cc40e44cee",
        member: Some(Member {
            name: "package/onnxruntime.dll",
            size: 17_799_168,
            sha256: "7f66f939a881baf4f46a2216496798edf4a1429878b646d12674aa62f27d8a25",
        }),
    }],
};

macro_rules! parakeet {
    ($file:literal) => {
        concat!(
            "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/2b137ccbd5ba5421c1e1391a227af0ab94a9beb5/",
            $file
        )
    };
}

/// NVIDIA Parakeet TDT 0.6B v3: 25 European languages, Polish among them,
/// with punctuation and capitals.
pub static PARAKEET: Source = Source {
    name: "Parakeet TDT 0.6B v3",
    author: "NVIDIA, converted by istupakov",
    licence: "CC-BY-4.0",
    licence_url: "https://creativecommons.org/licenses/by/4.0/",
    page: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx",
    files: &[
        File {
            path: "hearing/encoder.onnx",
            url: parakeet!("encoder-model.int8.onnx"),
            size: 636_386_400,
            sha256: "e8d4ad9e39f32d3fa75d7b688bd125fb9e4e471f84ef633254d8407982c80642",
            member: None,
        },
        File {
            path: "hearing/decoder.onnx",
            url: parakeet!("decoder_joint-model.int8.onnx"),
            size: 23_543_873,
            sha256: "d72f8bc415771d70a03ce0bc5cb4d585ea1affb38d6c8177b44552915e5863b6",
            member: None,
        },
        File {
            path: "hearing/features.onnx",
            url: parakeet!("nemo128.onnx"),
            size: 138_778,
            sha256: "52a876971ab68a567d3654ae5790234601146ca2808381204e00fdc5b99a3c07",
            member: None,
        },
        File {
            path: "hearing/vocab.txt",
            url: parakeet!("vocab.txt"),
            size: 93_939,
            sha256: "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
            member: None,
        },
    ],
};

/// Tells speech from other sound, so that silence is not written down as words.
pub static SILERO: Source = Source {
    name: "Silero VAD 6.3",
    author: "Silero Team",
    licence: "MIT",
    licence_url: "https://github.com/snakers4/silero-vad/blob/v6.3/LICENSE",
    page: "https://github.com/snakers4/silero-vad",
    files: &[File {
        path: "hearing/speech.onnx",
        url: "https://github.com/snakers4/silero-vad/raw/446da2ad95fc90d67a3b12e12ea3f5410b9b3ec4/src/silero_vad/data/silero_vad.onnx",
        size: 2204103,
        sha256: "f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31",
        member: None,
    }],
};

pub static HEARING: Pack = Pack {
    id: PackId::Hearing,
    sources: &[&PARAKEET, &SILERO, &RUNTIME],
};

macro_rules! supertonic {
    ($file:literal) => {
        concat!(
            "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/",
            $file
        )
    };
}

/// Supertonic 3: ten voices, 31 languages. Its licence allows any lawful use
/// except the ones it lists (such as pretending to be somebody), and the
/// owner accepts it by downloading: the app does not pass the model on.
pub static SUPERTONIC: Source = Source {
    name: "Supertonic 3",
    author: "Supertone",
    licence: "OpenRAIL-M",
    licence_url: "https://huggingface.co/Supertone/supertonic-3/blob/3cadd1ee6394adea1bd021217a0e650ede09a323/LICENSE",
    page: "https://huggingface.co/Supertone/supertonic-3",
    files: &[
        File {
            path: "speaking/duration.onnx",
            url: supertonic!("onnx/duration_predictor.onnx"),
            size: 3_700_147,
            sha256: "c3eb91414d5ff8a7a239b7fe9e34e7e2bf8a8140d8375ffb14718b1c639325db",
            member: None,
        },
        File {
            path: "speaking/text.onnx",
            url: supertonic!("onnx/text_encoder.onnx"),
            size: 36_416_150,
            sha256: "c7befd5ea8c3119769e8a6c1486c4edc6a3bc8365c67621c881bbb774b9902ff",
            member: None,
        },
        File {
            path: "speaking/sound.onnx",
            url: supertonic!("onnx/vector_estimator.onnx"),
            size: 256_534_781,
            sha256: "883ac868ea0275ef0e991524dc64f16b3c0376efd7c320af6b53f5b780d7c61c",
            member: None,
        },
        File {
            path: "speaking/vocoder.onnx",
            url: supertonic!("onnx/vocoder.onnx"),
            size: 101_424_195,
            sha256: "085de76dd8e8d5836d6ca66826601f615939218f90e519f70ee8a36ed2a4c4ba",
            member: None,
        },
        File {
            path: "speaking/letters.json",
            url: supertonic!("onnx/unicode_indexer.json"),
            size: 277_676,
            sha256: "9bf7346e43883a81f8645c81224f786d43c5b57f3641f6e7671a7d6c493cb24f",
            member: None,
        },
        File {
            path: "speaking/F1.json",
            url: supertonic!("voice_styles/F1.json"),
            size: 292_046,
            sha256: "bbdec6ee00231c2c742ad05483df5334cab3b52fda3ba38e6a07059c4563dbc2",
            member: None,
        },
        File {
            path: "speaking/F2.json",
            url: supertonic!("voice_styles/F2.json"),
            size: 292_423,
            sha256: "7c722c6a72707b1a77f035d67f0d1351ba187738e06f7683e8c72b1df3477fc6",
            member: None,
        },
        File {
            path: "speaking/F3.json",
            url: supertonic!("voice_styles/F3.json"),
            size: 290_794,
            sha256: "12f6ef2573baa2defa1128069cb59f203e3ab67c92af77b42df8a0e3a2f7c6ab",
            member: None,
        },
        File {
            path: "speaking/F4.json",
            url: supertonic!("voice_styles/F4.json"),
            size: 291_808,
            sha256: "c2fa764c1225a76dfc3e2c73e8aa4f70d9ee48793860eb34c295fff01c2e032b",
            member: None,
        },
        File {
            path: "speaking/F5.json",
            url: supertonic!("voice_styles/F5.json"),
            size: 291_479,
            sha256: "45966e73316415626cf41a7d1c6f3b4c70dbc1ba2bee5c1978ef0ce33244fc8d",
            member: None,
        },
        File {
            path: "speaking/M1.json",
            url: supertonic!("voice_styles/M1.json"),
            size: 291_748,
            sha256: "e35604687f5d23694b8e91593a93eec0e4eca6c0b02bb8ed69139ab2ea6b0a5b",
            member: None,
        },
        File {
            path: "speaking/M2.json",
            url: supertonic!("voice_styles/M2.json"),
            size: 292_055,
            sha256: "b76cbf62bac707c710cf0ae5aba5e31eea1a6339a9734bfae33ab98499534a50",
            member: None,
        },
        File {
            path: "speaking/M3.json",
            url: supertonic!("voice_styles/M3.json"),
            size: 290_198,
            sha256: "ea1ac35ccb91b0d7ecad533a2fbd0eec10c91513d8951e3b25fbba99954e159b",
            member: None,
        },
        File {
            path: "speaking/M4.json",
            url: supertonic!("voice_styles/M4.json"),
            size: 291_522,
            sha256: "ca8eefad4fcd989c9379032ff3e50738adc547eeb5e221b82593a6d7b3bac303",
            member: None,
        },
        File {
            path: "speaking/M5.json",
            url: supertonic!("voice_styles/M5.json"),
            size: 291_469,
            sha256: "dd22b92740314321f8ae11c5e87f8dd60d060f15dd3a632b5adf77f471f77af2",
            member: None,
        },
    ],
};

pub static SPEAKING: Pack = Pack {
    id: PackId::Speaking,
    sources: &[&SUPERTONIC, &RUNTIME],
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_download_is_pinned_and_encrypted_on_the_way() {
        for file in PackId::ALL.iter().flat_map(|p| p.pack().files()) {
            assert!(file.url.starts_with("https://"), "{}", file.url);
            for sha in [file.sha256, file.kept().1] {
                assert_eq!(sha.len(), 64, "{}", file.path);
                assert!(
                    sha.bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                );
            }
            // One fixed version, never a branch that can change.
            assert!(
                !["/main/", "/master/", "/latest/"]
                    .iter()
                    .any(|m| file.url.contains(m)),
                "{}",
                file.url
            );
            assert!(!file.path.contains("..") && !file.path.starts_with('/'));
        }
    }
}
