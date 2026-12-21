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
}

impl PackId {
    pub const ALL: &[Self] = &[Self::Hearing];

    pub fn pack(self) -> &'static Pack {
        match self {
            Self::Hearing => &HEARING,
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
