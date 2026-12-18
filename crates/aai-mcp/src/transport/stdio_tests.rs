use super::*;

async fn frames(input: &[u8], max: usize) -> Vec<Frame> {
    let mut reader = BufReader::with_capacity(16, input);
    let mut out = Vec::new();
    while let Some(frame) = read_frame(&mut reader, max).await.unwrap() {
        out.push(frame);
    }
    out
}

#[tokio::test]
async fn lines_are_framed_and_the_last_unterminated_line_is_kept() {
    let got = frames(b"{\"a\":1}\n\n{\"b\":2}\r\npartial", 1024).await;
    assert_eq!(
        got,
        vec![
            Frame::Line(b"{\"a\":1}".to_vec()),
            Frame::Line(Vec::new()),
            Frame::Line(b"{\"b\":2}\r".to_vec()),
            Frame::Line(b"partial".to_vec())
        ]
    );
}

#[tokio::test]
async fn an_oversized_line_is_dropped_without_buffering_it_and_framing_recovers() {
    let mut input = Vec::new();
    input.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":5,\"result\":\"");
    input.extend(std::iter::repeat_n(b'x', 100_000));
    input.extend_from_slice(b"\"}\n{\"ok\":true}\n");
    let got = frames(&input, 1000).await;
    assert_eq!(got.len(), 2);
    match &got[0] {
        Frame::Oversized { head, tail, total } => {
            assert_eq!(*total, input.len() - "{\"ok\":true}\n".len() - 1);
            assert!(head.len() <= FRAGMENT && tail.len() <= FRAGMENT);
            assert_eq!(jsonrpc::find_id_in_fragments(head, tail), Some(5));
        }
        other => panic!("expected an oversized frame, got {other:?}"),
    }
    assert_eq!(got[1], Frame::Line(b"{\"ok\":true}".to_vec()));
}
