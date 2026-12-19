//! Path confinement and robustness against truncated and malformed files.

mod common;

use aai_retools::ReLimits;
use aai_tools::ToolStatus;
use common::{Fixture, make_dir_link, own_binary, stored_zip, tiny_elf};
use serde_json::json;

const FILE_TOOLS: [&str; 6] = [
    "re.identify",
    "re.headers",
    "re.strings",
    "re.hexdump",
    "re.entropy",
    "re.archive_list",
];

#[tokio::test]
async fn paths_must_stay_inside_the_workspace() {
    let f = Fixture::new().await;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.bin"), b"outside").unwrap();
    let abs = outside.path().join("secret.bin").display().to_string();
    for tool in FILE_TOOLS {
        for bad in [
            "../secret.bin",
            "..\\..\\secret.bin",
            abs.as_str(),
            "a.bin:stream",
            "\\\\server\\share\\x",
        ] {
            f.fails(tool, json!({"path": bad}), "path_rejected").await;
        }
    }
    f.fails(
        "re.diff",
        json!({"path": "x", "other": abs}),
        "path_rejected",
    )
    .await;
}

#[tokio::test]
async fn links_out_of_the_workspace_are_rejected() {
    let f = Fixture::new().await;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.bin"), b"outside").unwrap();
    if !make_dir_link(&f.path("link"), outside.path()) {
        eprintln!("skipping: cannot create a directory link here");
        return;
    }
    for tool in FILE_TOOLS {
        f.fails(tool, json!({"path": "link/secret.bin"}), "path_rejected")
            .await;
    }
}

#[tokio::test]
async fn configured_roots_narrow_the_workspace() {
    let f = Fixture::with(&["samples"], ReLimits::default()).await;
    f.write("samples/ok.bin", b"inside the root");
    f.write("notes/other.bin", b"inside the workspace, outside the root");
    f.ok("re.identify", json!({"path": "samples/ok.bin"})).await;
    let r = f
        .fails(
            "re.identify",
            json!({"path": "notes/other.bin"}),
            "path_rejected",
        )
        .await;
    assert!(
        r.error
            .unwrap()
            .message
            .contains("outside the folders configured")
    );
}

#[tokio::test]
async fn sensitive_missing_and_non_files() {
    let f = Fixture::new().await;
    f.write(".env", b"API_KEY=secret");
    f.write("dir/x.bin", b"x");
    f.fails("re.strings", json!({"path": ".env"}), "sensitive_path")
        .await;
    let r = f
        .registry
        .invoke(
            &f.ctx(&["fs.sensitive"]),
            "re.identify",
            json!({"path": ".env"}),
        )
        .await;
    assert_eq!(r.status, ToolStatus::Success, "{:?}", r.error);
    f.fails("re.identify", json!({"path": "missing.bin"}), "not_found")
        .await;
    f.fails("re.identify", json!({"path": "dir"}), "invalid_arguments")
        .await;
}

/// Deterministic pseudo-random bytes (xorshift), so failures reproduce.
fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

/// Every prefix length and corruption must give a result, never a panic.
async fn hammer(f: &Fixture, name: &str, original: &[u8]) {
    let mut cuts: Vec<usize> = vec![
        0, 1, 2, 4, 16, 63, 64, 65, 0x40, 0x80, 0x100, 0x200, 0x400, 0x1000,
    ];
    cuts.extend([
        original.len() / 3,
        original.len() / 2,
        original.len().saturating_sub(1),
    ]);
    let mut samples: Vec<Vec<u8>> = cuts
        .into_iter()
        .filter(|&c| c <= original.len())
        .map(|c| original[..c].to_vec())
        .collect();
    for seed in 1..=12u64 {
        let mut m = original.to_vec();
        let flips = noise(seed, 64);
        for pair in flips.chunks(2) {
            if m.is_empty() {
                break;
            }
            // Corrupt the headers, where the parsers look first.
            let at = (usize::from(pair[0]) * 7 + usize::from(pair[1])) % m.len().min(1024);
            m[at] = pair[1];
        }
        samples.push(m);
    }
    for (i, sample) in samples.iter().enumerate() {
        let rel = format!("fuzz/{name}-{i}.bin");
        f.write(&rel, sample);
        for tool in FILE_TOOLS {
            let r = f.call(tool, json!({"path": rel})).await;
            let code = r.error.as_ref().map(|e| e.code.as_str());
            assert_ne!(
                code,
                Some("panicked"),
                "{tool} panicked on {rel}: {:?}",
                r.error
            );
            assert!(
                matches!(r.status, ToolStatus::Success | ToolStatus::Error),
                "{tool} on {rel}: {:?}",
                r.status
            );
            if r.status == ToolStatus::Error {
                assert!(
                    !r.error.unwrap().message.is_empty(),
                    "{tool}: errors explain themselves"
                );
            }
        }
        let r = f
            .call(
                "re.diff",
                json!({"path": rel, "other": format!("fuzz/{name}-0.bin")}),
            )
            .await;
        assert_eq!(
            r.status,
            ToolStatus::Success,
            "re.diff on {rel}: {:?}",
            r.error
        );
    }
}

#[tokio::test]
async fn truncated_and_corrupted_elf() {
    let f = Fixture::new().await;
    hammer(&f, "elf", &tiny_elf()).await;
}

#[tokio::test]
async fn truncated_and_corrupted_zip() {
    let f = Fixture::new().await;
    let zip = stored_zip(&[("a.txt", b"hello"), ("b/c.bin", &[0u8; 64])]);
    hammer(&f, "zip", &zip).await;
}

#[tokio::test]
async fn truncated_and_corrupted_own_binary() {
    let f = Fixture::new().await;
    let me = own_binary();
    // Keep the run quick: the headers live at the front.
    let head = &me[..me.len().min(256 * 1024)];
    hammer(&f, "self", head).await;
}

#[tokio::test]
async fn random_noise_with_magic_prefixes() {
    let f = Fixture::new().await;
    for (i, magic) in [
        &b"MZ"[..],
        b"\x7fELF\x02\x01\x01",
        b"\xcf\xfa\xed\xfe",
        b"\xca\xfe\xba\xbe\x00\x00\x00\x02",
        b"PK\x05\x06",
    ]
    .iter()
    .enumerate()
    {
        let mut data = magic.to_vec();
        data.extend(noise(i as u64 + 100, 600));
        hammer(&f, &format!("noise{i}"), &data).await;
    }
}
