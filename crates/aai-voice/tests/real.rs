//! With the real models. Not run by CI: they are 1.1 GB. To run them, point
//! `AAI_VOICE_FOLDER` at a folder the app (or the first test) downloaded to:
//!
//! `cargo test -p aai-voice --test real --release -- --ignored --nocapture`
//!
//! `AAI_VOICE_SAMPLES` is a folder of 16 kHz mono 16-bit `.wav` files, each
//! with what is said in it in a `.txt` next to it.

use aai_voice::audio::{Loudspeaker, Microphone, OpenLoudspeaker, OpenMicrophone, Queue};
use aai_voice::mouth::{Choice, Family, Line, OpenMouth, RealMouths};
use aai_voice::packs::{PackId, RUNTIME_DLL};
use aai_voice::service::PackState;
use aai_voice::worker::{OpenEars, WorkerEars};
use aai_voice::{SpeakState, SpeakWith, VoiceEvent, VoiceProblem, VoiceService};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// `AAI_VOICE_WORKER`, or the one built with these tests.
fn worker() -> PathBuf {
    std::env::var_os("AAI_VOICE_WORKER").map_or_else(
        || env!("CARGO_BIN_EXE_aai-voice-worker").into(),
        PathBuf::from,
    )
}

fn folder(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("set {name}")))
}

fn samples(wav: &[u8]) -> Vec<f32> {
    let data = wav.windows(4).position(|w| w == b"data").unwrap() + 8;
    wav[data..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0)
        .collect()
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

/// Words that have to be changed, added or left out.
fn mistakes(said: &[String], heard: &[String]) -> usize {
    let mut row: Vec<usize> = (0..=heard.len()).collect();
    for (i, a) in said.iter().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, b) in heard.iter().enumerate() {
            let changed = corner + usize::from(a != b);
            corner = row[j + 1];
            row[j + 1] = changed.min(row[j] + 1).min(corner + 1);
        }
    }
    row[heard.len()]
}

/// Downloads everything for real and tries it, as the app does.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "downloads 1.1 GB"]
async fn the_real_download_arrives_and_works() {
    let folder = folder("AAI_VOICE_FOLDER");
    let voice = VoiceService::with(aai_voice::service::Setup {
        folder: folder.clone(),
        microphone: std::sync::Arc::new(aai_voice::audio::SystemMicrophone),
        ears: std::sync::Arc::new(WorkerEars { program: worker() }),
        mouths: std::sync::Arc::new(RealMouths { program: worker() }),
        loudspeaker: std::sync::Arc::new(aai_voice::audio::SystemLoudspeaker),
        packs: PackId::pack,
        http: reqwest::Client::builder().https_only(true).build().unwrap(),
    });
    let mut events = voice.subscribe();
    let started = Instant::now();
    for id in PackId::ALL {
        voice.install(*id);
        loop {
            if let Ok(VoiceEvent::Pack { status }) = events.recv().await
                && status.id == *id
                && matches!(status.state, PackState::Missing | PackState::Ready)
            {
                assert_eq!((status.state, status.problem), (PackState::Ready, None));
                break;
            }
        }
        println!("{id:?} downloaded and tried in {:?}", started.elapsed());
    }
    // The library has no way to reach the network by itself.
    let library = std::fs::read(folder.join(RUNTIME_DLL))
        .unwrap()
        .to_ascii_lowercase();
    for name in [
        &b"winhttp.dll"[..],
        b"wininet.dll",
        b"ws2_32.dll",
        b"events.data.microsoft",
    ] {
        assert!(
            !library.windows(name.len()).any(|w| w == name),
            "{}",
            String::from_utf8_lossy(name)
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the downloaded models and samples"]
async fn speech_becomes_text() {
    let ears = WorkerEars { program: worker() };
    let started = Instant::now();
    let mut ears = ears.open(folder("AAI_VOICE_FOLDER")).await.unwrap();
    println!("loaded in {:?}", started.elapsed());
    let (mut wrong, mut all, mut sound_time, mut work_time) = (0, 0, 0.0, 0.0);
    let mut files: Vec<_> = std::fs::read_dir(folder("AAI_VOICE_SAMPLES"))
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "wav"))
        .collect();
    files.sort();
    for path in &files {
        let said = std::fs::read_to_string(path.with_extension("txt")).unwrap();
        let sound = samples(&std::fs::read(path).unwrap());
        sound_time += sound.len() as f64 / 16_000.0;
        let started = Instant::now();
        let heard = ears.transcribe(sound).await.unwrap().unwrap_or_default();
        work_time += started.elapsed().as_secs_f64();
        let (said, heard_words) = (words(&said), words(&heard));
        wrong += mistakes(&said, &heard_words);
        all += said.len();
        println!("{} | {heard}", path.file_name().unwrap().to_string_lossy());
    }
    let rate = 100.0 * wrong as f64 / all as f64;
    println!(
        "{} files, {all} words, {rate:.1}% wrong, {:.2} s of work per second of sound",
        files.len(),
        work_time / sound_time
    );
    assert!(rate < 15.0);
    for silence in [
        vec![0.0; 32_000],
        (0..32_000)
            .map(|i| ((i * 7919) % 1000) as f32 / 1e5 - 0.005)
            .collect(),
    ] {
        assert_eq!(ears.transcribe(silence).await.unwrap(), None);
    }
}

/// What the voices say is written down again and compared. The files are kept
/// in `AAI_VOICE_OUT`, for a person to listen to. Nothing is played.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the downloaded models"]
async fn text_becomes_speech() {
    let program = worker();
    let mut ears = (WorkerEars {
        program: program.clone(),
    })
    .open(folder("AAI_VOICE_FOLDER"))
    .await
    .unwrap();
    let mouths = RealMouths { program };
    let text = |language: &str| match language {
        "pl" => {
            "Plan na piątek jest gotowy. Zostało 15% budżetu, czyli 1250 zł. \
             Spotkanie zaczyna się o 14:30, a wersja 0.1.3 wychodzi 21 grudnia."
        }
        _ => {
            "The plan for Friday is ready. 15% of the budget is left, that is $1,250. \
             The meeting starts at 14:30, and version 0.1.3 comes out in December."
        }
    };
    let mut voices = Vec::new();
    for language in ["pl", "en"] {
        voices
            .extend(aai_voice::worker::VOICES.map(|v| (Family::Natural, v.to_string(), language)));
        let windows = mouths.windows_voices();
        println!("{windows:?}");
        voices.extend(
            windows
                .into_iter()
                .filter(|v| v.language.starts_with(language))
                .map(|v| (Family::Windows, v.id, language)),
        );
    }
    let mut open = None;
    for (n, (family, voice, language)) in voices.into_iter().enumerate() {
        if open.as_ref().is_none_or(|(f, _)| *f != family) {
            let started = Instant::now();
            let mouth = mouths.open(family, folder("AAI_VOICE_FOLDER")).await;
            open = Some((family, mouth.unwrap()));
            println!("{family:?} loaded in {:?}", started.elapsed());
        }
        let lang = aai_voice::spoken::Lang::of(language).unwrap();
        let line = Line {
            text: aai_voice::spoken::prepare(text(language), lang),
            language: language.into(),
            voice,
            speed: 1.0,
        };
        let started = Instant::now();
        let mouth = &mut open.as_mut().unwrap().1;
        let sound = mouth.say(&line).await.unwrap();
        let work = started.elapsed().as_secs_f32();
        let seconds = sound.samples.len() as f32 / sound.rate as f32;
        let name = line.voice.rsplit('\\').next().unwrap();
        keep(
            &format!("{n:02}-{language}-{name}.wav"),
            &sound.samples,
            sound.rate,
        );
        let mut resampler = aai_voice::audio::Resampler::new(sound.rate, 16_000);
        let mut again = resampler.push(&sound.samples);
        again.extend(resampler.finish());
        let heard = ears.transcribe(again).await.unwrap().unwrap_or_default();
        println!("{language} {name}: {seconds:.1} s made in {work:.1} s | {heard}");
        assert!(heard.to_lowercase().contains(if language == "pl" {
            "piątek"
        } else {
            "friday"
        }));
    }
}

fn keep(name: &str, sound: &[f32], rate: u32) {
    let Some(folder) = std::env::var_os("AAI_VOICE_OUT") else {
        return;
    };
    let size = sound.len() as u32 * 2;
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 2).to_le_bytes());
    wav.extend(b"\x02\0\x10\0data");
    wav.extend(size.to_le_bytes());
    for s in sound {
        wav.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(PathBuf::from(folder).join(name), wav).unwrap();
}

/// A room in which the microphone hears the loudspeaker and, over it, a person.
/// Everything runs as fast as in real life. Nothing is recorded or played.
#[derive(Default)]
struct Room {
    ear: Mutex<Option<tokio::sync::mpsc::UnboundedSender<Vec<f32>>>>,
    voice: Arc<Mutex<Option<Arc<Queue>>>>,
    person: Mutex<VecDeque<f32>>,
    /// How much of the voice comes back into the microphone, in thousandths.
    echo: AtomicU32,
}
/// A closed loudspeaker is silent, whatever was still waiting.
struct Playing(Arc<Mutex<Option<Arc<Queue>>>>, Arc<Queue>);
impl Drop for Playing {
    fn drop(&mut self) {
        self.0.lock().unwrap().take_if(|q| Arc::ptr_eq(q, &self.1));
    }
}
const ROOM_RATE: u32 = 16_000;
impl Microphone for Room {
    fn open(&self) -> Result<OpenMicrophone, VoiceProblem> {
        let (tx, sound) = tokio::sync::mpsc::unbounded_channel();
        *self.ear.lock().unwrap() = Some(tx);
        Ok(OpenMicrophone {
            rate: ROOM_RATE,
            sound,
            device: Box::new(()),
        })
    }
}
impl Loudspeaker for Room {
    fn open(&self) -> Result<OpenLoudspeaker, VoiceProblem> {
        let queue = Arc::new(Queue::default());
        *self.voice.lock().unwrap() = Some(queue.clone());
        Ok(OpenLoudspeaker {
            rate: ROOM_RATE,
            delay: Duration::from_millis(30),
            device: Box::new(Playing(self.voice.clone(), queue.clone())),
            queue,
        })
    }
}
impl Room {
    async fn run(self: Arc<Self>) {
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        loop {
            tick.tick().await;
            let mut sound = vec![0.0; 320];
            if let Some(voice) = &*self.voice.lock().unwrap() {
                voice.take(&mut sound);
            }
            let echo = self.echo.load(Relaxed) as f32 / 1000.0;
            let mut person = self.person.lock().unwrap();
            for s in &mut sound {
                *s = *s * echo + person.pop_front().unwrap_or(0.0);
            }
            if let Some(ear) = &*self.ear.lock().unwrap() {
                let _ = ear.send(sound);
            }
        }
    }
}

/// What the app said must never come back as the owner's words. Loudspeakers:
/// it does not listen while it speaks. Headphones: the owner interrupts.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the downloaded models and samples"]
async fn a_conversation_is_held_and_the_voice_is_never_taken_for_the_owner() {
    let room = Arc::new(Room::default());
    let voice = VoiceService::with(aai_voice::service::Setup {
        folder: folder("AAI_VOICE_FOLDER"),
        microphone: room.clone(),
        ears: Arc::new(WorkerEars { program: worker() }),
        mouths: Arc::new(RealMouths { program: worker() }),
        loudspeaker: room.clone(),
        packs: PackId::pack,
        http: reqwest::Client::new(),
    });
    tokio::spawn(room.clone().run());
    let mut files: Vec<_> = std::fs::read_dir(folder("AAI_VOICE_SAMPLES"))
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "wav"))
        .collect();
    files.sort();
    let own = "Plan na piątek jest gotowy, a zespół dostał już wiadomość. \
               Zostało nam jeszcze sprawdzenie raportu i wysłanie go do klienta. \
               Najpierw przejrzę tabele, potem opiszę wyniki i na końcu dodam wykresy. ";
    for (headphones, echo) in [(false, 900), (true, 10)] {
        voice.set_headphones(headphones);
        room.echo.store(echo, Relaxed);
        let turn = voice.hands_free().await.unwrap();
        let (mut wrong, mut all) = (0, 0);
        for path in files.iter().take(8) {
            let mut events = voice.subscribe();
            let id = voice
                .speak(SpeakWith {
                    voice: Choice::parse("natural:F1").unwrap(),
                    speed: 1.0,
                    likely: "pl".into(),
                })
                .unwrap();
            let asked = Instant::now();
            for _ in 0..3 {
                voice.speak_more(id, own);
            }
            let state = async |events: &mut tokio::sync::broadcast::Receiver<VoiceEvent>| loop {
                if let Ok(VoiceEvent::Speaking { id: of, state }) = events.recv().await
                    && of == id
                    && state != SpeakState::Preparing
                {
                    return state;
                }
            };
            assert_eq!(state(&mut events).await, SpeakState::Speaking);
            let first = asked.elapsed();
            let nothing = tokio::time::timeout(Duration::from_secs(8), voice.next_turn(turn));
            if let Ok(heard) = nothing.await {
                panic!("it heard itself: {heard:?}");
            }
            assert_eq!(voice.status().speaking, Some(id), "it interrupted itself");
            if !headphones {
                voice.hush(Some(id));
                // As long as somebody needs to look up and begin.
                tokio::time::sleep(Duration::from_millis(800)).await;
            }
            let sound = samples(&std::fs::read(path).unwrap());
            let long = sound.len() as f32 / 16_000.0;
            room.person.lock().unwrap().extend(sound);
            let began = Instant::now();
            assert_eq!(
                state(&mut events).await,
                SpeakState::Ended { problem: None }
            );
            let silent = began.elapsed();
            let mut text = voice.next_turn(turn).await.unwrap();
            let written = began.elapsed().as_secs_f32() - long;
            // A long pause makes two messages of it.
            while let Ok(more) =
                tokio::time::timeout(Duration::from_secs(4), voice.next_turn(turn)).await
            {
                text = format!("{text} {}", more.unwrap());
            }
            let said = std::fs::read_to_string(path.with_extension("txt")).unwrap();
            println!(
                "headphones {headphones}: first sound after {first:?}; silent {silent:?} after \
                 the owner began; text {written:.1} s after their last word | {said} | {text}"
            );
            let (said, heard, own) = (words(&said), words(&text), words(own));
            for three in heard.windows(3) {
                assert!(!own.windows(3).any(|w| w == three), "its own words: {text}");
            }
            wrong += mistakes(&said, &heard);
            all += said.len();
        }
        let rate = 100.0 * wrong as f64 / all as f64;
        println!("headphones {headphones}: {all} words, {rate:.1}% wrong");
        assert!(rate < 20.0);
        voice.cancel(Some(turn));
        // The microphone closes a moment later.
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    voice.stop_all();
}
