//! Listening and downloading, with a microphone and ears made for the test
//! and a web server on this computer.

use aai_voice::audio::{Microphone, OpenMicrophone};
use aai_voice::packs::{File, Member, Pack, PackId, Source};
use aai_voice::service::{EndReason, PackProblem, PackState, Setup};
use aai_voice::worker::{Ears, OpenEars};
use aai_voice::{Heard, VoiceEvent, VoiceProblem, VoiceService};
use futures::future::BoxFuture;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

macro_rules! file {
    ($path:literal, $member:expr) => {
        File {
            path: $path,
            url: concat!("http://voice.test/", $path),
            size: 0,
            sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            member: $member,
        }
    };
}
static EMPTY: Source = Source {
    name: "",
    author: "",
    licence: "",
    licence_url: "",
    page: "",
    files: &[file!("hearing/a", None)],
};
/// A pack that is there as soon as its empty file is.
static SMALL: Pack = Pack {
    id: PackId::Hearing,
    sources: &[&EMPTY],
};

#[derive(Default)]
struct Room {
    sound: Mutex<Option<tokio::sync::mpsc::UnboundedSender<Vec<f32>>>>,
    open: Arc<AtomicBool>,
    opened: AtomicUsize,
}
struct Closes(Arc<AtomicBool>);
impl Drop for Closes {
    fn drop(&mut self) {
        self.0.store(false, SeqCst);
    }
}
impl Microphone for Room {
    fn open(&self) -> Result<OpenMicrophone, VoiceProblem> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        *self.sound.lock().unwrap() = Some(tx);
        self.open.store(true, SeqCst);
        self.opened.fetch_add(1, SeqCst);
        Ok(OpenMicrophone {
            rate: 16_000,
            sound: rx,
            device: Box::new(Closes(self.open.clone())),
        })
    }
}
impl Room {
    fn say(&self, seconds: f32) {
        let sound = vec![0.25; (16_000.0 * seconds) as usize];
        self.sound
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .send(sound)
            .unwrap();
    }
    fn unplug(&self) {
        self.sound.lock().unwrap().take();
    }
}

/// Says how long the sound was, or `None` for silence; or never answers.
struct Counting {
    stuck: bool,
}
impl OpenEars for Counting {
    fn open(&self, _: PathBuf) -> BoxFuture<'_, Result<Box<dyn Ears>, String>> {
        let stuck = self.stuck;
        Box::pin(async move { Ok(Box::new(Counting { stuck }) as Box<dyn Ears>) })
    }
}
impl Ears for Counting {
    fn transcribe(&mut self, sound: Vec<f32>) -> BoxFuture<'_, Result<Option<String>, String>> {
        Box::pin(async move {
            if self.stuck {
                std::future::pending::<()>().await;
            }
            let tenths = sound.iter().filter(|s| **s != 0.0).count() / 1600;
            Ok((tenths > 0).then(|| format!("{tenths} tenths")))
        })
    }
}

struct Desk {
    voice: VoiceService,
    room: Arc<Room>,
    folder: tempfile::TempDir,
}

fn desk(stuck: bool) -> Desk {
    let folder = tempfile::tempdir().unwrap();
    let room = Arc::new(Room::default());
    let voice = VoiceService::with(Setup {
        folder: folder.path().into(),
        microphone: room.clone(),
        ears: Arc::new(Counting { stuck }),
        packs: |_| &SMALL,
        http: reqwest::Client::new(),
    });
    Desk {
        voice,
        room,
        folder,
    }
}

impl Desk {
    fn ready(self) -> Self {
        std::fs::create_dir_all(self.folder.path().join("hearing")).unwrap();
        std::fs::write(self.folder.path().join("hearing/a"), "").unwrap();
        self
    }
}

#[tokio::test]
async fn nothing_opens_the_microphone_before_the_download() {
    let desk = desk(false);
    assert_eq!(desk.voice.listen().await, Err(VoiceProblem::NotInstalled));
    assert_eq!(desk.room.opened.load(SeqCst), 0);
    assert_eq!(desk.voice.status().packs[0].state, PackState::Missing);
}

#[tokio::test]
async fn what_was_said_becomes_text_and_the_microphone_closes() {
    let desk = desk(false).ready();
    let mut events = desk.voice.subscribe();
    let id = desk.voice.listen().await.unwrap();
    assert!(desk.room.open.load(SeqCst));
    assert_eq!(desk.voice.status().listening, Some(id));
    assert_eq!(
        desk.voice.listen().await,
        Err(VoiceProblem::AlreadyListening)
    );
    desk.room.say(0.5);
    // The word that was still being said when the button was let go.
    let (heard, ()) = tokio::join!(desk.voice.finish(id), async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        desk.room.say(0.2);
    });
    let heard = heard.unwrap();
    assert_eq!(
        heard.heard,
        Heard::Text {
            text: "7 tenths".into()
        }
    );
    assert!((heard.seconds - 0.7).abs() < 0.01);
    assert!(!desk.room.open.load(SeqCst));
    assert_eq!(desk.voice.status().listening, None);
    assert!(matches!(events.recv().await, Ok(VoiceEvent::Level { level, .. }) if level > 0.5));
    // No event carries the words.
    while let Ok(event) = events.try_recv() {
        assert!(!serde_json::to_string(&event).unwrap().contains("tenths"));
    }
    assert_eq!(desk.voice.finish(id).await, Err(VoiceProblem::NotListening));
}

#[tokio::test]
async fn silence_is_not_words() {
    let desk = desk(false).ready();
    let id = desk.voice.listen().await.unwrap();
    assert_eq!(desk.voice.finish(id).await.unwrap().heard, Heard::Nothing);
}

#[tokio::test]
async fn cancelling_and_stopping_close_the_microphone_and_forget_the_sound() {
    let desk = desk(false).ready();
    let id = desk.voice.listen().await.unwrap();
    desk.room.say(0.5);
    desk.voice.cancel(Some(id));
    assert_eq!(desk.voice.finish(id).await, Err(VoiceProblem::NotListening));

    let id = desk.voice.listen().await.unwrap();
    let mut events = desk.voice.subscribe();
    desk.room.say(0.5);
    desk.voice.stop_all();
    loop {
        if let VoiceEvent::Ended { id: ended, reason } = events.recv().await.unwrap() {
            assert_eq!((ended, reason), (id, EndReason::Stopped));
            break;
        }
    }
    assert!(!desk.room.open.load(SeqCst));
    assert_eq!(desk.voice.finish(id).await, Err(VoiceProblem::NotListening));
    // Afterwards the owner can speak again.
    let id = desk.voice.listen().await.unwrap();
    desk.room.say(0.3);
    assert_eq!(
        desk.voice.finish(id).await.unwrap().heard,
        Heard::Text {
            text: "3 tenths".into()
        }
    );
}

#[tokio::test]
async fn a_stop_also_ends_the_writing_down() {
    let desk = desk(true).ready();
    let id = desk.voice.listen().await.unwrap();
    desk.room.say(0.5);
    let (heard, ()) = tokio::join!(desk.voice.finish(id), async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        desk.voice.stop_all();
    });
    assert_eq!(heard, Err(VoiceProblem::Stopped));
}

#[tokio::test]
async fn an_unplugged_microphone_is_said_and_what_came_before_is_kept() {
    let desk = desk(false).ready();
    let mut events = desk.voice.subscribe();
    let id = desk.voice.listen().await.unwrap();
    desk.room.say(0.4);
    desk.room.unplug();
    while !matches!(
        events.recv().await.unwrap(),
        VoiceEvent::Ended {
            reason: EndReason::MicrophoneLost,
            ..
        }
    ) {}
    assert_eq!(
        desk.voice.finish(id).await.unwrap().heard,
        Heard::Text {
            text: "4 tenths".into()
        }
    );
}

#[tokio::test(start_paused = true)]
async fn a_forgotten_microphone_closes_by_itself() {
    let desk = desk(false).ready();
    desk.voice.listen().await.unwrap();
    tokio::time::sleep(aai_voice::service::LONGEST_RECORDING + Duration::from_secs(1)).await;
    assert!(!desk.room.open.load(SeqCst));
}

// ---- downloads -----------------------------------------------------------------------------

/// "hello voice", as it is and inside a .tgz.
const HELLO: &[u8] = b"hello voice";
const HELLO_SHA: &str = "7c1fb7f5d979509eb9505b6837438c2dea95086b49289daddbbf68839f60a51b";
const TGZ: &[u8] = include_bytes!("hello.tgz");
static DOWNLOADED: Source = Source {
    files: &[
        File {
            path: "hearing/plain",
            url: "http://voice.test/plain",
            size: HELLO.len() as u64,
            sha256: HELLO_SHA,
            member: None,
        },
        File {
            path: "runtime/packed",
            url: "http://voice.test/packed",
            size: TGZ.len() as u64,
            sha256: "80f71bba0cd8e67be2aa1a4c3c5e46937a787b224b41470b9d5175b2f8ba1c30",
            member: Some(Member {
                name: "package/hello.txt",
                size: HELLO.len() as u64,
                sha256: HELLO_SHA,
            }),
        },
    ],
    ..EMPTY_PARTS
};
const EMPTY_PARTS: Source = Source {
    name: "",
    author: "",
    licence: "",
    licence_url: "",
    page: "",
    files: &[],
};
static BIGGER: Pack = Pack {
    id: PackId::Hearing,
    sources: &[&DOWNLOADED],
};

/// Answers `/plain` and `/packed`; `spoil` changes a byte of the first.
async fn server(spoil: bool, ranges: Arc<Mutex<Vec<String>>>) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                if socket.read_exact(&mut byte).await.is_err() {
                    break;
                }
                request.push(byte[0]);
            }
            let request = String::from_utf8(request).unwrap().to_lowercase();
            let mut body = if request.starts_with("get /plain") {
                HELLO.to_vec()
            } else {
                TGZ.to_vec()
            };
            if spoil {
                body[3] ^= 1;
            }
            let from = request
                .lines()
                .find_map(|l| l.strip_prefix("range: bytes="));
            let (status, body) = match from {
                Some(from) => {
                    ranges.lock().unwrap().push(from.to_string());
                    let from: usize = from.trim_end_matches('-').parse().unwrap();
                    ("206 Partial Content", body.split_off(from))
                }
                None => ("200 OK", body),
            };
            let head = format!(
                "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(&body).await.unwrap();
        }
    });
    address
}

async fn downloading(spoil: bool, ranges: Arc<Mutex<Vec<String>>>) -> Desk {
    let address = server(spoil, ranges).await;
    let mut desk = desk(false);
    desk.voice = VoiceService::with(Setup {
        folder: desk.folder.path().into(),
        microphone: desk.room.clone(),
        ears: Arc::new(Counting { stuck: false }),
        packs: |_| &BIGGER,
        http: reqwest::Client::builder()
            .resolve("voice.test", address)
            .no_proxy()
            .build()
            .unwrap(),
    });
    desk
}

/// Installs and waits for the end.
async fn install(desk: &Desk) -> aai_voice::service::PackStatus {
    let mut events = desk.voice.subscribe();
    assert!(desk.voice.install(PackId::Hearing).is_some());
    loop {
        if let VoiceEvent::Pack { status } = events.recv().await.unwrap()
            && matches!(status.state, PackState::Missing | PackState::Ready)
        {
            return status;
        }
    }
}

#[tokio::test]
async fn a_download_is_checked_unpacked_and_can_be_deleted() {
    let desk = downloading(false, Arc::default()).await;
    let status = install(&desk).await;
    // The test's ears never hear the trial sentence, so it says so instead of claiming it works.
    assert_eq!(
        (status.state, status.problem),
        (PackState::Ready, Some(PackProblem::DoesNotWork))
    );
    let at = |p: &str| desk.folder.path().join(p);
    assert_eq!(std::fs::read(at("hearing/plain")).unwrap(), HELLO);
    assert_eq!(std::fs::read(at("runtime/packed")).unwrap(), HELLO);
    assert!(!at("runtime/packed.part").exists());
    desk.voice.remove(PackId::Hearing).await.unwrap();
    assert!(!at("hearing/plain").exists() && !at("runtime/packed").exists());
    assert_eq!(desk.voice.status().packs[0].state, PackState::Missing);
}

#[tokio::test]
async fn an_interrupted_download_goes_on_where_it_ended() {
    let ranges = Arc::default();
    let desk = downloading(false, Arc::clone(&ranges)).await;
    std::fs::create_dir_all(desk.folder.path().join("hearing")).unwrap();
    std::fs::write(desk.folder.path().join("hearing/plain.part"), &HELLO[..4]).unwrap();
    assert_eq!(install(&desk).await.state, PackState::Ready);
    assert_eq!(*ranges.lock().unwrap(), ["4-"]);
    assert_eq!(
        std::fs::read(desk.folder.path().join("hearing/plain")).unwrap(),
        HELLO
    );
}

#[tokio::test]
async fn a_changed_file_is_thrown_away() {
    let desk = downloading(true, Arc::default()).await;
    let status = install(&desk).await;
    assert_eq!(
        (status.state, status.problem),
        (PackState::Missing, Some(PackProblem::WrongFile))
    );
    let left: Vec<_> = std::fs::read_dir(desk.folder.path().join("hearing"))
        .unwrap()
        .collect();
    assert!(left.is_empty(), "{left:?}");
}
