use wccf_server_log::{Line, MAX_LINE_BYTES, SjisLineDecoder};

/// Our own text as Shift-JIS bytes; the crate carries no game-derived text.
fn sjis(text: &str) -> Vec<u8> {
    let (bytes, _, unmappable) = encoding_rs::SHIFT_JIS.encode(text);
    assert!(!unmappable, "{text:?} does not encode to Shift-JIS");
    bytes.into_owned()
}

fn decode(chunks: &[&[u8]]) -> Vec<Line> {
    let mut decoder = SjisLineDecoder::new();
    let mut lines = Vec::new();
    for chunk in chunks {
        decoder.feed(chunk, &mut lines);
    }
    decoder.finish(&mut lines);
    lines
}

fn texts(lines: &[Line]) -> Vec<&str> {
    lines.iter().map(|line| line.text.as_str()).collect()
}

#[test]
fn sjis_decode_line() {
    let input = sjis("サーバーを起動しました\n試合の準備ができました\n");
    let lines = decode(&[&input]);
    assert_eq!(
        texts(&lines),
        ["サーバーを起動しました", "試合の準備ができました"]
    );
    assert!(lines.iter().all(|line| !line.truncated));
}

#[test]
fn sjis_decode_split_char() {
    // 接 is the bytes 0x90 0xda: the first chunk ends after its lead byte.
    let input = sjis("接続しました\n");
    assert_eq!(
        texts(&decode(&[&input[..1], &input[1..]])),
        ["接続しました"]
    );
    assert_eq!(
        texts(&decode(&[
            &input[..1],
            &input[1..2],
            &input[2..5],
            &input[5..]
        ])),
        ["接続しました"]
    );
}

#[test]
fn sjis_decode_crlf() {
    let mut input = sjis("あ\r\nい");
    input.push(b'\n');
    assert_eq!(texts(&decode(&[&input])), ["あ", "い"]);

    // あ is two bytes, so the cut falls between the CR and the LF.
    assert_eq!(texts(&decode(&[&input[..3], &input[3..]])), ["あ", "い"]);
}

#[test]
fn sjis_decode_invalid() {
    let mut input = sjis("前");
    input.extend([0xFF, 0xFE]); // bytes Shift-JIS does not map
    input.extend(sjis("後"));
    input.push(0x82); // a lead byte with no trail byte before the line end
    input.push(b'\n');
    input.extend(sjis("次の行\n"));
    let lines = decode(&[&input]);
    assert_eq!(texts(&lines), ["前\u{FFFD}\u{FFFD}後\u{FFFD}", "次の行"]);
    assert!(lines.iter().all(|line| !line.truncated));
}

#[test]
fn sjis_decode_long_line() {
    let mut input = vec![b'a'; MAX_LINE_BYTES + 100];
    input.push(b'\n');
    input.extend(sjis("次の行\n"));
    let lines = decode(&[&input]);
    assert_eq!(lines.len(), 2);
    assert!(lines[0].truncated);
    assert_eq!(lines[0].text, "a".repeat(MAX_LINE_BYTES));
    assert_eq!(lines[1].text, "次の行");
    assert!(!lines[1].truncated);

    // Cut inside a six-byte-per-character run of three-byte characters: whole characters only.
    let mut input = sjis(&"あ".repeat(MAX_LINE_BYTES / 3 + 1));
    input.push(b'\n');
    let lines = decode(&[&input]);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].truncated);
    assert_eq!(lines[0].text.len(), MAX_LINE_BYTES / 3 * 3);
    assert!(lines[0].text.chars().all(|c| c == 'あ'));
}

#[test]
fn sjis_decode_crlf_at_limit() {
    // The CR of CRLF is the line ending, not text: a line of exactly MAX_LINE_BYTES is not cut.
    for ending in [b"\r\n".as_slice(), b"\n"] {
        let mut input = vec![b'a'; MAX_LINE_BYTES];
        input.extend_from_slice(ending);
        input.extend(sjis("次の行\n"));
        let lines = decode(&[&input]);
        assert_eq!(lines.len(), 2);
        assert!(!lines[0].truncated);
        assert_eq!(lines[0].text, "a".repeat(MAX_LINE_BYTES));
        assert_eq!(lines[1].text, "次の行");
    }

    // The same line with its CRLF split between two chunks.
    let mut input = vec![b'a'; MAX_LINE_BYTES];
    input.extend_from_slice(b"\r\n");
    let lines = decode(&[&input[..MAX_LINE_BYTES + 1], &input[MAX_LINE_BYTES + 1..]]);
    assert_eq!(lines.len(), 1);
    assert!(!lines[0].truncated);
    assert_eq!(lines[0].text, "a".repeat(MAX_LINE_BYTES));
}

#[test]
fn sjis_decode_long_line_chunks() {
    // Three times the cut, in 10 000-byte chunks: the line is cut in one feed and goes on for
    // several more, so the cut state crosses feed calls.
    let mut input = sjis(&"あ".repeat(MAX_LINE_BYTES));
    input.push(b'\n');
    input.extend(sjis("次の行\n"));
    let chunks: Vec<&[u8]> = input.chunks(10_000).collect();
    assert!(chunks.len() > 6);
    let lines = decode(&chunks);
    assert_eq!(lines.len(), 2);
    assert!(lines[0].truncated);
    assert_eq!(lines[0].text.chars().count(), MAX_LINE_BYTES / 3);
    assert!(lines[0].text.chars().all(|c| c == 'あ'));
    assert_eq!(lines[1].text, "次の行");
    assert!(!lines[1].truncated);
}
