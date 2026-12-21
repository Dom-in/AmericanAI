//! What a running process has printed so far, for a screen that shows it
//! live. A cancelled process returns no output from
//! [`super::run_process`]; the tap still holds it.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// The most recent output of one process, both streams in the order they
/// arrived. Cheap to clone; every clone sees the same output.
#[derive(Debug, Clone)]
pub struct OutputTap {
    inner: Arc<Mutex<Tail>>,
}

#[derive(Debug)]
struct Tail {
    bytes: VecDeque<u8>,
    cap: usize,
    cut: bool,
}

impl OutputTap {
    /// Keep at most the last `cap` bytes.
    pub fn new(cap: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Tail {
                bytes: VecDeque::new(),
                cap,
                cut: false,
            })),
        }
    }

    fn tail(&self) -> std::sync::MutexGuard<'_, Tail> {
        // Output bytes have no invariant a panic could break.
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn push(&self, chunk: &[u8]) {
        let mut t = self.tail();
        t.bytes.extend(chunk);
        let excess = t.bytes.len().saturating_sub(t.cap);
        if excess > 0 {
            t.bytes.drain(..excess);
            t.cut = true;
        }
    }

    /// The output so far, and whether its beginning was dropped. A cut
    /// output starts at a line break, so half a value is never shown.
    pub fn snapshot(&self) -> (String, bool) {
        let (bytes, cut) = {
            let t = self.tail();
            (t.bytes.iter().copied().collect::<Vec<u8>>(), t.cut)
        };
        let start = match bytes.iter().position(|b| *b == b'\n') {
            Some(i) if cut => i + 1,
            None if cut => bytes.len(),
            _ => 0,
        };
        (String::from_utf8_lossy(&bytes[start..]).into_owned(), cut)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_end_from_a_line_start() {
        let tap = OutputTap::new(10);
        tap.push(b"one\n");
        assert_eq!(tap.snapshot(), ("one\n".into(), false));
        tap.push(b"secret=abc\nend\n");
        assert_eq!(tap.snapshot(), ("end\n".into(), true));
    }

    #[test]
    fn one_endless_line_is_not_shown_in_half() {
        let tap = OutputTap::new(4);
        tap.push(b"abcdefgh");
        assert_eq!(tap.snapshot(), (String::new(), true));
    }
}
