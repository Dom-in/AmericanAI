use super::*;
use crate::testutil::Rng;
use serde_json::json;

fn limits(max: usize) -> OutputLimits {
    OutputLimits {
        default: OutputLimit {
            max_bytes: max,
            head_percent: 60,
        },
        per_tool: BTreeMap::new(),
    }
}

#[test]
fn short_output_is_untouched() {
    let t = truncate_output("x", "c1", "hello", &limits(100));
    assert_eq!(t.text, "hello");
    assert!(t.handle.is_none());
}

#[test]
fn long_text_keeps_head_and_tail_and_a_handle() {
    let content: String = (0..2000).map(|i| format!("line {i}\n")).collect();
    let t = truncate_output("shell", "call_7", &content, &limits(1000));
    assert!(t.text.len() <= 1000, "{}", t.text.len());
    assert!(t.text.starts_with("line 0\n"));
    assert!(t.text.ends_with("line 1999\n"));
    let h = t.handle.unwrap();
    assert_eq!(h.id, "call_7");
    assert!(t.text.contains(&format!("offset {}", h.offset)));
    assert_eq!(&content[..h.offset], &t.text[..h.offset]);
}

#[test]
fn per_tool_limit_overrides_default() {
    let mut l = limits(100_000);
    l.per_tool.insert(
        "grep".into(),
        OutputLimit {
            max_bytes: 300,
            head_percent: 100,
        },
    );
    let content = "x".repeat(5000);
    assert!(truncate_output("grep", "c", &content, &l).text.len() <= 300);
    assert_eq!(truncate_output("ls", "c", &content, &l).text.len(), 5000);
}

#[test]
fn never_cuts_inside_a_character_property() {
    let mut rng = Rng::new(7);
    let alphabet = ['a', 'é', '世', '🎉', '\n', ' '];
    for _ in 0..300 {
        let n = rng.below(3000) as usize;
        let s: String = (0..n).map(|_| alphabet[rng.below(6) as usize]).collect();
        let max = 256 + rng.below(1500) as usize;
        let head_percent = rng.below(101) as u8;
        let l = OutputLimits {
            default: OutputLimit {
                max_bytes: max,
                head_percent,
            },
            per_tool: BTreeMap::new(),
        };
        let t = truncate_output("t", "id", &s, &l);
        // `text` is a String, so it is valid UTF-8 by construction; check
        // the size bound and that head + tail are real slices of the input.
        assert!(t.text.len() <= max, "{} > {max}", t.text.len());
        if let Some(h) = &t.handle {
            assert!(s.is_char_boundary(h.offset));
            assert!(t.text.starts_with(&s[..h.offset]));
            // Fetching from the handle walks the whole rest.
            let mut off = h.offset;
            let mut rebuilt = s[..h.offset].to_owned();
            loop {
                let sl = fetch_slice(&s, off, 1 + rng.below(200) as usize);
                rebuilt.push_str(&sl.text);
                match sl.next_offset {
                    Some(n) => off = n,
                    None => break,
                }
            }
            assert_eq!(rebuilt, s);
        } else {
            assert_eq!(t.text, s);
        }
    }
}

#[test]
fn json_keeps_keys_and_shortens_arrays_and_strings() {
    let v = json!({
        "items": (0..500).collect::<Vec<_>>(),
        "log": "z".repeat(10_000),
        "meta": {"page": 1, "tags": ["a", "b"]}
    });
    let content = serde_json::to_string_pretty(&v).unwrap();
    let t = truncate_output("api", "c9", &content, &limits(2000));
    assert!(t.structured);
    assert!(t.text.len() <= 2000);
    let body = t.text.split("\n[JSON shortened").next().unwrap();
    let parsed: serde_json::Value = serde_json::from_str(body).unwrap();
    for k in ["items", "log", "meta"] {
        assert!(parsed.get(k).is_some(), "{k} missing");
    }
    assert_eq!(parsed["meta"]["page"], 1);
    assert!(parsed["items"].as_array().unwrap().len() < 500);
    assert_eq!(t.handle.unwrap().offset, 0);
}

#[test]
fn invalid_json_falls_back_to_text() {
    let content = format!("{{ not json {}", "q".repeat(5000));
    let t = truncate_output("api", "c", &content, &limits(800));
    assert!(!t.structured);
    assert!(t.text.len() <= 800);
}

#[test]
fn fetch_slice_rounds_offsets_to_boundaries() {
    let s = "é世🎉";
    let sl = fetch_slice(s, 1, 1);
    assert_eq!(sl.offset, 0);
    assert_eq!(sl.text, "é");
    assert_eq!(fetch_slice(s, 100, 5).text, "");
    assert_eq!(fetch_slice(s, 100, 5).next_offset, None);
}
