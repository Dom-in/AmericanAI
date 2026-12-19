//! Reading framed lines from the server's stdout and stderr.

use super::*;

/// One line read from the server.
#[derive(Debug, PartialEq)]
pub(super) enum Frame {
    Line(Vec<u8>),
    /// The line exceeded the limit; only its two ends were kept.
    Oversized {
        head: Vec<u8>,
        tail: Vec<u8>,
        total: usize,
    },
}

/// Read one newline-terminated frame without ever buffering more than
/// `max` bytes (plus one read buffer) of it. `Ok(None)` is end of stream.
pub(super) async fn read_frame<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max: usize,
) -> std::io::Result<Option<Frame>> {
    let mut line: Vec<u8> = Vec::new();
    let mut total = 0usize;
    let mut oversized: Option<(Vec<u8>, Vec<u8>)> = None;
    loop {
        let buffer = reader.fill_buf().await?;
        if buffer.is_empty() {
            if total == 0 {
                return Ok(None);
            }
            break;
        }
        let newline = buffer.iter().position(|b| *b == b'\n');
        let chunk = &buffer[..newline.unwrap_or(buffer.len())];
        total += chunk.len();
        match &mut oversized {
            Some((_, tail)) => {
                tail.extend_from_slice(chunk);
                if tail.len() > FRAGMENT {
                    tail.drain(..tail.len() - FRAGMENT);
                }
            }
            None => {
                line.extend_from_slice(chunk);
                if line.len() > max {
                    let head = line[..FRAGMENT.min(line.len())].to_vec();
                    let tail = line[line.len().saturating_sub(FRAGMENT)..].to_vec();
                    line = Vec::new();
                    oversized = Some((head, tail));
                }
            }
        }
        let consumed = chunk.len() + usize::from(newline.is_some());
        reader.consume(consumed);
        if newline.is_some() {
            break;
        }
    }
    Ok(Some(match oversized {
        Some((head, tail)) => Frame::Oversized { head, tail, total },
        None => Frame::Line(line),
    }))
}

pub(super) async fn read_loop<R: AsyncRead + Unpin>(shared: Arc<Shared>, stdout: R) {
    let mut reader = BufReader::with_capacity(64 * 1024, stdout);
    let reason = loop {
        match read_frame(&mut reader, shared.limits.max_message_bytes).await {
            Ok(Some(Frame::Line(bytes))) => shared.handle_line(&bytes).await,
            Ok(Some(Frame::Oversized { head, tail, total })) => {
                shared.handle_oversized(&head, &tail, total)
            }
            Ok(None) => break "the server process closed its output".to_string(),
            Err(error) => break format!("reading from the server failed: {error}"),
        }
    };
    shared.drain_stderr().await;
    shared.mark_closed(&reason);
}

pub(super) async fn stderr_loop<R: AsyncRead + Unpin>(shared: Arc<Shared>, stderr: R) {
    let mut reader = BufReader::with_capacity(8 * 1024, stderr);
    // Stderr is free-form; a "line" longer than this is cut into pieces.
    let max = shared.limits.log_line_chars.max(16) * 4;
    loop {
        match read_frame(&mut reader, max).await {
            Ok(Some(Frame::Line(bytes))) => {
                shared.log.lock().push(&String::from_utf8_lossy(&bytes))
            }
            Ok(Some(Frame::Oversized { head, .. })) => {
                shared.log.lock().push(&String::from_utf8_lossy(&head))
            }
            Ok(None) | Err(_) => break,
        }
    }
    shared.stderr_done.send_replace(true);
}
