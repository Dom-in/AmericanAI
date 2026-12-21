//! The computer's own microphone (WASAPI shared mode, the device chosen in
//! Windows). It belongs to one thread that ends when the owner lets go.

use super::{Microphone, OpenMicrophone};
use crate::VoiceProblem;

pub struct SystemMicrophone;

#[cfg(windows)]
mod windows {
    use super::*;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{ErrorKind, Sample, SampleFormat, SizedSample};
    use std::sync::mpsc as std_mpsc;
    use std::time::Duration;
    use tokio::sync::mpsc;

    /// A device that has not answered by now will not.
    const OPEN_WITHIN: Duration = Duration::from_secs(5);

    /// Tells the thread that owns the device to close it.
    struct Close(#[allow(dead_code)] std_mpsc::Sender<()>);

    impl Microphone for SystemMicrophone {
        fn open(&self) -> Result<OpenMicrophone, VoiceProblem> {
            if !super::privacy_allows() {
                return Err(VoiceProblem::MicrophoneRefused);
            }
            let (sound, heard) = mpsc::unbounded_channel();
            let (opened, answer) = std_mpsc::sync_channel(1);
            let (close, closed) = std_mpsc::channel::<()>();
            std::thread::Builder::new()
                .name("microphone".into())
                .spawn(move || match start(sound) {
                    Ok((stream, rate)) => {
                        if opened.send(Ok(rate)).is_ok() {
                            // Ends when `Close` is dropped.
                            let _ = closed.recv();
                        }
                        drop(stream);
                    }
                    Err(problem) => {
                        let _ = opened.send(Err(problem));
                    }
                })
                .map_err(|_| VoiceProblem::EngineFailed)?;
            let rate = answer
                .recv_timeout(OPEN_WITHIN)
                .map_err(|_| VoiceProblem::MicrophoneBusy)??;
            Ok(OpenMicrophone {
                rate,
                sound: heard,
                device: Box::new(std::sync::Mutex::new(Close(close))),
            })
        }

        fn is_locked_away(&self) -> bool {
            super::windows_is_locked()
        }
    }

    fn start(sound: mpsc::UnboundedSender<Vec<f32>>) -> Result<(cpal::Stream, u32), VoiceProblem> {
        let device = cpal::default_host()
            .default_input_device()
            .ok_or(VoiceProblem::NoMicrophone)?;
        let config = device.default_input_config().map_err(problem)?;
        let rate = config.sample_rate();
        let stream = match config.sample_format() {
            SampleFormat::F32 => listen::<f32>(&device, config, sound),
            SampleFormat::I16 => listen::<i16>(&device, config, sound),
            SampleFormat::I32 => listen::<i32>(&device, config, sound),
            SampleFormat::U8 => listen::<u8>(&device, config, sound),
            other => {
                tracing::warn!(format = %other, "the microphone's sound format is not supported");
                Err(VoiceProblem::NoMicrophone)
            }
        }?;
        stream.play().map_err(problem)?;
        Ok((stream, rate))
    }

    fn listen<T: SizedSample + Send + 'static>(
        device: &cpal::Device,
        config: cpal::SupportedStreamConfig,
        sound: mpsc::UnboundedSender<Vec<f32>>,
    ) -> Result<cpal::Stream, VoiceProblem>
    where
        f32: cpal::FromSample<T>,
    {
        let channels = usize::from(config.channels()).max(1);
        // Emptied when the device goes away: that ends the sound.
        let sound = std::sync::Arc::new(std::sync::Mutex::new(Some(sound)));
        let lost = sound.clone();
        device
            .build_input_stream(
                config.config(),
                move |data: &[T], _: &cpal::InputCallbackInfo| {
                    let Ok(sound) = sound.lock() else { return };
                    let Some(sound) = sound.as_ref() else { return };
                    let mono = data
                        .chunks_exact(channels)
                        .map(|f| {
                            f.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / channels as f32
                        })
                        .collect();
                    let _ = sound.send(mono);
                },
                move |e| match e.kind() {
                    // The stream goes on.
                    ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied | ErrorKind::Xrun => {}
                    _ => {
                        tracing::warn!(error = %e, "the microphone stopped");
                        if let Ok(mut lost) = lost.lock() {
                            lost.take();
                        }
                    }
                },
                Some(OPEN_WITHIN),
            )
            .map_err(problem)
    }

    fn problem(e: cpal::Error) -> VoiceProblem {
        tracing::warn!(error = %e, "the microphone could not be opened");
        match e.kind() {
            ErrorKind::PermissionDenied => VoiceProblem::MicrophoneRefused,
            ErrorKind::DeviceBusy => VoiceProblem::MicrophoneBusy,
            _ => VoiceProblem::NoMicrophone,
        }
    }
}

#[cfg(not(windows))]
impl Microphone for SystemMicrophone {
    fn open(&self) -> Result<OpenMicrophone, VoiceProblem> {
        Err(VoiceProblem::NoMicrophone)
    }
}

/// Windows' own switches: Settings, Privacy, Microphone. With one of them off
/// Windows may hand out silence instead of an error, so they are read first.
#[cfg(windows)]
pub fn privacy_allows() -> bool {
    const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    ![
        (HKEY_LOCAL_MACHINE, STORE.to_string()),
        (HKEY_CURRENT_USER, STORE.to_string()),
        (HKEY_CURRENT_USER, format!(r"{STORE}\NonPackaged")),
    ]
    .iter()
    .any(|(root, key)| read_value(*root, key).is_some_and(|v| v.eq_ignore_ascii_case("deny")))
}

#[cfg(not(windows))]
pub fn privacy_allows() -> bool {
    true
}

/// Whether the lock screen of this session is shown. `false` when Windows does not say.
#[cfg(windows)]
fn windows_is_locked() -> bool {
    use windows_sys::Win32::System::RemoteDesktop::{
        WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTSFreeMemory, WTSINFOEXW,
        WTSQuerySessionInformationW, WTSSessionInfoEx,
    };
    let mut info: *mut u16 = std::ptr::null_mut();
    let mut bytes = 0;
    // SAFETY: Windows allocates `info`; it is read only if it holds the whole
    // structure at the level it names, and freed once.
    unsafe {
        let told = WTSQuerySessionInformationW(
            std::ptr::null_mut(),
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &raw mut info,
            &raw mut bytes,
        );
        if told == 0 || info.is_null() {
            return false;
        }
        let mut locked = false;
        if bytes as usize >= size_of::<WTSINFOEXW>() {
            let read = info.cast::<WTSINFOEXW>().read_unaligned();
            locked = read.Level == 1
                && read.Data.WTSInfoExLevel1.SessionFlags == WTS_SESSIONSTATE_LOCK as i32;
        }
        WTSFreeMemory(info.cast());
        locked
    }
}

#[cfg(windows)]
fn read_value(root: windows_sys::Win32::System::Registry::HKEY, key: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RRF_RT_REG_SZ, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, name) = (wide(key), wide("Value"));
    let mut text = [0u16; 32];
    let mut bytes = size_of_val(&text) as u32;
    // SAFETY: both names are terminated, and `text` is `bytes` long.
    let result = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            text.as_mut_ptr().cast(),
            &raw mut bytes,
        )
    };
    (result == 0).then(|| {
        let len = text.iter().position(|c| *c == 0).unwrap_or(text.len());
        String::from_utf16_lossy(&text[..len])
    })
}
