//! Shift-JIS (CP932) decoding of the server programs' log text into UTF-8 lines.
//!
//! The original wccfd, control and match write Shift-JIS text to their console and to
//! `var\log\*.log`. This crate turns those bytes, fed in chunks as a pipe or a growing file
//! delivers them, into complete UTF-8 lines that the port's Server page can show.
//!
//! ```
//! use wccf_server_log::SjisLineDecoder;
//!
//! let mut decoder = SjisLineDecoder::new();
//! let mut lines = Vec::new();
//! decoder.feed(b"time 12:34:56  start\n", &mut lines);
//! decoder.finish(&mut lines);
//! assert_eq!(lines[0].text, "time 12:34:56  start");
//! assert!(!lines[0].truncated);
//! ```
//!
//! The decoder is Shift-JIS as defined by the Encoding Standard, which covers the CP932
//! extensions the Japanese Windows programs emit. Bytes the encoding does not map become
//! U+FFFD and decoding continues.

use encoding_rs::{CoderResult, SHIFT_JIS};

/// Longest line kept, in UTF-8 bytes. A longer line is cut here and flagged.
pub const MAX_LINE_BYTES: usize = 64 * 1024;

/// A complete log line.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Line {
    /// The line's text, UTF-8.
    pub text: String,
    /// The line was longer than [`MAX_LINE_BYTES`] and was cut there; the rest was dropped.
    pub truncated: bool,
}

/// Decodes a Shift-JIS byte stream into lines.
///
/// Bytes may arrive in chunks of any size: a character split between two chunks decodes
/// whole. Both `\r\n` and `\n` end a line. Malformed bytes decode to U+FFFD. A line longer
/// than [`MAX_LINE_BYTES`] is cut there, flagged, and the rest of it is dropped.
pub struct SjisLineDecoder {
    decoder: encoding_rs::Decoder,
    line: String,
    truncated: bool,
    /// Output of a cut line's dropped tail: decoded only to keep the decoder in step.
    scratch: String,
    /// Bytes arrived since the last line, so [`finish`](Self::finish) has one to emit.
    pending: bool,
    /// The last chunk ended with CR, held until the next byte says whether an LF follows.
    cr: bool,
}

impl Default for SjisLineDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl SjisLineDecoder {
    pub fn new() -> Self {
        Self {
            decoder: SHIFT_JIS.new_decoder_without_bom_handling(),
            line: String::new(),
            truncated: false,
            scratch: String::new(),
            pending: false,
            cr: false,
        }
    }

    /// Feeds the next chunk of the stream and appends every line it completes to `out`.
    pub fn feed(&mut self, bytes: &[u8], out: &mut Vec<Line>) {
        let mut rest = bytes;
        if self.cr {
            // The previous chunk ended with a CR: an LF now ends the line, anything else is text.
            self.cr = false;
            match rest.split_first() {
                Some((&b'\n', tail)) => {
                    self.end_line(out);
                    rest = tail;
                }
                Some(_) => self.decode(b"\r", false),
                None => {
                    self.cr = true;
                    return;
                }
            }
        }
        // 0x0a is never a trail byte in Shift-JIS, so the raw scan finds every line end.
        while let Some(end) = rest.iter().position(|&b| b == b'\n') {
            self.pending = true;
            // The CR of this CRLF ends the line, so it is never text and never counts.
            let body = &rest[..end];
            let body = body.strip_suffix(b"\r").unwrap_or(body);
            self.decode(body, false);
            rest = &rest[end + 1..];
            self.end_line(out);
        }
        if !rest.is_empty() {
            self.pending = true;
            // A CR at the chunk end may be the first half of a CRLF: hold it for the next byte.
            match rest.strip_suffix(b"\r") {
                Some(body) => {
                    self.decode(body, false);
                    self.cr = true;
                }
                None => self.decode(rest, false),
            }
        }
    }

    /// Ends the stream and appends the last line when it had no line ending.
    pub fn finish(&mut self, out: &mut Vec<Line>) {
        if self.pending {
            // A CR held at the end of the stream ended its line.
            self.cr = false;
            self.end_line(out);
        }
    }

    fn end_line(&mut self, out: &mut Vec<Line>) {
        // A lead byte left over at the line end is malformed: this call writes its U+FFFD.
        self.decode(&[], true);
        // The finished decoder must not be used again; the next line starts from a fresh one.
        self.decoder = SHIFT_JIS.new_decoder_without_bom_handling();
        out.push(Line {
            text: std::mem::take(&mut self.line),
            truncated: std::mem::take(&mut self.truncated),
        });
        self.pending = false;
    }

    /// Decodes `src` into the current line, or into `scratch` once the line is cut.
    fn decode(&mut self, mut src: &[u8], last: bool) {
        let Self {
            decoder,
            line,
            truncated,
            scratch,
            ..
        } = self;
        loop {
            // Take only what the line can still hold, so a long line does not decode the whole
            // chunk into a buffer that is cut anyway.
            let take = if *truncated {
                src.len().min(8 * 1024)
            } else {
                src.len()
                    .min(MAX_LINE_BYTES.saturating_sub(line.len()) / 3 + 4)
            };
            let dst = if *truncated {
                &mut *scratch
            } else {
                &mut *line
            };
            // `decode_to_string` never grows the String, so reserve the worst case.
            dst.reserve(take.saturating_mul(3).saturating_add(4));
            let (result, read, _) = decoder.decode_to_string(&src[..take], dst, last);
            src = &src[read..];
            if *truncated {
                scratch.clear();
            } else if line.len() > MAX_LINE_BYTES {
                line.truncate(floor_char_boundary(line, MAX_LINE_BYTES));
                *truncated = true;
            }
            if read == 0 || (matches!(result, CoderResult::InputEmpty) && src.is_empty()) {
                break;
            }
        }
    }
}

/// The largest index no greater than `limit` that is a character boundary of `text`.
fn floor_char_boundary(text: &str, limit: usize) -> usize {
    let mut cut = limit.min(text.len());
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    cut
}
