//! The measured error rates of the entropy heuristic.

use super::*;

const WORDS: &[&str] = &[
    "user",
    "account",
    "request",
    "response",
    "handler",
    "service",
    "factory",
    "manager",
    "controller",
    "repository",
    "config",
    "settings",
    "session",
    "message",
    "channel",
    "company",
    "employee",
    "task",
    "project",
    "workflow",
    "approval",
    "policy",
    "audit",
    "event",
    "model",
    "provider",
    "gateway",
    "router",
    "storage",
    "memory",
    "bridge",
    "device",
    "tool",
    "result",
    "error",
    "status",
    "index",
    "value",
    "buffer",
    "stream",
    "client",
    "server",
    "worker",
    "queue",
    "cache",
    "token",
    "parser",
    "builder",
    "visitor",
    "adapter",
    "version",
    "update",
    "create",
    "delete",
    "get",
    "set",
    "list",
    "find",
    "load",
    "save",
    "http",
    "json",
    "html",
    "utf8",
    "sha256",
    "v2",
    "x64",
    "id",
];

fn cap(w: &str) -> String {
    let mut c = w.chars();
    c.next()
        .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
        .unwrap_or_default()
}

/// Material that ordinarily appears in logs and audit details and is not secret.
fn benign(rng: &mut Rng, i: usize) -> String {
    let n = 3 + rng.below(5);
    let words: Vec<&str> = (0..n).map(|_| rng.pick(WORDS)).collect();
    match i % 8 {
        0 => format!(
            "{}-{}-{}-{}-{}",
            rng.string(HEX, 8),
            rng.string(HEX, 4),
            rng.string(HEX, 4),
            rng.string(HEX, 4),
            rng.string(HEX, 12)
        ),
        1 => {
            let len = if rng.below(2) == 0 { 40 } else { 64 };
            rng.string(HEX, len)
        }
        2 => format!("{}_{}", words.join("_"), rng.below(100)),
        3 => words.iter().map(|w| cap(w)).collect::<String>() + &rng.below(10).to_string(),
        4 => format!(
            "crates/aai-{}/src/{}/{}_{}.rs",
            words[0],
            words[1],
            words[2],
            rng.below(20)
        ),
        5 => format!(
            "https://{}.example.com/api/v{}/{}/{}/{}",
            words[0],
            1 + rng.below(3),
            words[1],
            rng.below(100_000),
            words[2]
        ),
        6 => format!(
            "{}-{}-{}.{}.{}-beta.{}",
            words[0],
            words[1],
            words[2],
            rng.below(10),
            rng.below(30),
            rng.below(10)
        ),
        _ => {
            format!(
                "{}{}{}",
                words[0],
                cap(words[1]),
                words[2..].iter().map(|w| cap(w)).collect::<String>()
            ) + &format!("V{}", rng.below(9))
        }
    }
}

/// Random key material in the encodings real secrets use.
fn secret_like(rng: &mut Rng, i: usize) -> String {
    let an = alnum();
    let len = 32 + rng.below(33);
    match i % 4 {
        0 => rng.string(&an, len),
        1 => rng.string(&format!("{an}-_"), len),
        2 => rng.string(&format!("{an}+/"), len),
        _ => {
            let short = 24 + rng.below(8);
            rng.string(&an, short)
        }
    }
}

fn flagged(text: &str) -> bool {
    find_secrets(text).iter().any(|f| f.kind == "high_entropy")
}

/// The numbers quoted in `redact.rs` and the README come from here.
#[test]
fn entropy_heuristic_error_rates_are_as_documented() {
    let mut rng = Rng(0x5EED_CAFE_F00D_1234);
    const N: usize = 2000;

    let benign_samples: Vec<String> = (0..N).map(|i| benign(&mut rng, i)).collect();
    let false_positives: Vec<&String> = benign_samples.iter().filter(|s| flagged(s)).collect();
    let fp_rate = false_positives.len() as f64 / N as f64;

    let secrets: Vec<String> = (0..N).map(|i| secret_like(&mut rng, i)).collect();
    let found = secrets.iter().filter(|s| flagged(s)).count();
    let recall = found as f64 / N as f64;
    let short: Vec<&String> = secrets.iter().filter(|s| s.len() < 32).collect();
    let short_recall = short.iter().filter(|s| flagged(s)).count() as f64 / short.len() as f64;

    // Base64 of ordinary text is NOT secret but looks random to any entropy
    // test. Reported separately: it is the known cost of the heuristic.
    let encoded: Vec<String> = (0..500)
        .map(|_| {
            let sentence: Vec<&str> = (0..6).map(|_| rng.pick(WORDS)).collect();
            data_encoding::BASE64
                .encode(format!("{} {}", sentence.join(" "), rng.below(1000)).as_bytes())
        })
        .collect();
    let encoded_rate = encoded.iter().filter(|s| flagged(s)).count() as f64 / encoded.len() as f64;

    println!(
        "entropy heuristic: false positives {:.2}% ({} of {N}); recall {:.2}% (24-31 chars: {:.2}%); base64 of text flagged {:.1}%",
        fp_rate * 100.0,
        false_positives.len(),
        recall * 100.0,
        short_recall * 100.0,
        encoded_rate * 100.0
    );
    assert!(
        fp_rate <= 0.01,
        "false-positive rate {fp_rate} above the documented 1%: {:?}",
        &false_positives[..false_positives.len().min(5)]
    );
    assert!(recall >= 0.97, "recall {recall} below the documented 97%");
    assert!(
        short_recall >= 0.90,
        "recall on 24-31 character secrets {short_recall} below the documented 90%"
    );

    // Lower-case hex secrets are invisible to the heuristic (stated limit).
    let hex_secrets = (0..200).filter(|_| flagged(&rng.string(HEX, 64))).count();
    assert_eq!(hex_secrets, 0);
}
