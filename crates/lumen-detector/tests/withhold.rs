//! A non-frame candidate's introducer never reaches the VT parser, and the
//! genuine output that follows still does. The VT parser here is the real one:
//! it treats `ESC _` as the start of a string and discards output until the
//! string ends, so an introducer that leaked through would hide what follows.

use lumen_detector::{Detector, Event, HeaderCheck, TAG};
use vte::{Params, Parser, Perform};

const INTRODUCERS: [&[u8]; 3] = [b"\x1b_", b"\xc2\x9f", b"\x9f"];

#[derive(Default)]
struct Screen(String);

impl Perform for Screen {
    fn print(&mut self, c: char) {
        self.0.push(c);
    }
    fn execute(&mut self, _byte: u8) {}
    fn hook(&mut self, _: &Params, _: &[u8], _: bool, _: char) {}
    fn put(&mut self, _byte: u8) {}
    fn unhook(&mut self) {}
    fn osc_dispatch(&mut self, _: &[&[u8]], _: bool) {}
    fn csi_dispatch(&mut self, _: &Params, _: &[u8], _: bool, _: char) {}
    fn esc_dispatch(&mut self, _: &[u8], _: bool, _: u8) {}
}

/// What the VT parser prints for the bytes the detector passed on.
fn printed(events: &[Event], follow: &[u8]) -> String {
    let mut bytes: Vec<u8> = events
        .iter()
        .flat_map(|e| match e {
            Event::Output(b) => b.clone(),
            _ => Vec::new(),
        })
        .collect();
    bytes.extend_from_slice(follow);
    let mut parser = Parser::new();
    let mut screen = Screen::default();
    parser.advance(&mut screen, &bytes);
    screen.0
}

struct RefuseAll;

impl HeaderCheck for RefuseAll {
    fn prefix_len(&self, kind: u8) -> usize {
        if kind < 0x80 { 4 } else { 0 }
    }
    fn accept(&mut self, _: u8, _: usize, _: &[u8]) -> bool {
        false
    }
}

fn frame(intro: &[u8], kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = intro.to_vec();
    v.extend_from_slice(&TAG);
    v.push(kind);
    v.extend_from_slice(&u32::try_from(payload.len()).unwrap_or(0).to_be_bytes());
    v.extend_from_slice(payload);
    v
}

#[test]
fn wrong_tag_introducer_is_withheld() {
    for intro in INTRODUCERS {
        let mut s = intro.to_vec();
        // The 13 bytes after the introducer are the header, shown as escaped text.
        s.extend_from_slice(b"NOTATAG!.....visible");
        let mut d = Detector::default();
        let mut out = Vec::new();
        d.feed(&s, &mut out);
        d.finish(&mut out);
        assert!(printed(&out, b"").contains("visible"), "{intro:?}");
    }
}

#[test]
fn refused_header_introducer_is_withheld() {
    for intro in INTRODUCERS {
        let mut s = frame(intro, 3, b"BAD!more bytes");
        s.extend_from_slice(b"visible");
        let mut d = Detector::default();
        let mut out = Vec::new();
        d.feed_checked(&s, &mut out, &mut RefuseAll);
        d.finish(&mut out);
        assert!(printed(&out, b"").contains("visible"), "{intro:?}");
    }
}

#[test]
fn over_limit_introducer_is_withheld() {
    for intro in INTRODUCERS {
        let mut s = frame(intro, 4, &[7u8; 9]);
        s.extend_from_slice(b"visible");
        let mut d = Detector::new(8);
        let mut out = Vec::new();
        d.feed(&s, &mut out);
        d.finish(&mut out);
        assert!(printed(&out, b"").contains("visible"), "{intro:?}");
    }
}

#[test]
fn partial_introducer_at_end_of_stream_is_withheld() {
    for intro in INTRODUCERS {
        for cut in 0..TAG.len() {
            let mut s = intro.to_vec();
            s.extend_from_slice(&TAG[..cut]);
            let mut d = Detector::default();
            let mut out = Vec::new();
            d.feed(&s, &mut out);
            d.finish(&mut out);
            // The output that comes after the stream resumes must still print.
            assert!(
                printed(&out, b"visible").contains("visible"),
                "{intro:?} cut {cut}"
            );
        }
    }
}

#[test]
fn a_prefix_that_is_not_an_introducer_is_still_output() {
    let mut d = Detector::default();
    let mut out = Vec::new();
    d.feed(b"a\x1b[31mred\x1b[0m b", &mut out);
    d.finish(&mut out);
    let all: Vec<u8> = out
        .iter()
        .flat_map(|e| match e {
            Event::Output(b) => b.clone(),
            _ => Vec::new(),
        })
        .collect();
    assert_eq!(all, b"a\x1b[31mred\x1b[0m b");
}

#[test]
fn utf8_text_with_a_0x9f_continuation_byte_is_not_damaged() {
    // U+00DF has 0x9F as its second byte; so do U+0178 and U+271F.
    let text = "ß Ÿ ✟ 日本語 𝟘 ünï";
    let bytes = text.as_bytes();
    assert!(bytes.contains(&0x9f));
    for cut in 0..=bytes.len() {
        let mut d = Detector::default();
        let mut out = Vec::new();
        d.feed(&bytes[..cut], &mut out);
        d.feed(&bytes[cut..], &mut out);
        d.finish(&mut out);
        let got: Vec<u8> = out
            .iter()
            .flat_map(|e| match e {
                Event::Output(b) => b.clone(),
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(got, bytes, "cut {cut}");
    }
}

#[test]
fn raw_c1_introducer_after_an_open_utf8_lead_byte_is_text_not_a_frame() {
    // Documented exception: 0x9F continues the sequence started by 0xC3.
    let mut s = vec![0xc3];
    s.extend_from_slice(&[0x9f]);
    s.extend_from_slice(&TAG);
    s.push(1);
    s.extend_from_slice(&0u32.to_be_bytes());
    let mut d = Detector::default();
    let mut out = Vec::new();
    d.feed(&s, &mut out);
    d.finish(&mut out);
    assert!(
        out.iter().all(|e| !matches!(e, Event::Frame { .. })),
        "{out:?}"
    );
    // With no open sequence the same bytes are a frame.
    let mut s = vec![b'a', 0x9f];
    s.extend_from_slice(&TAG);
    s.push(1);
    s.extend_from_slice(&0u32.to_be_bytes());
    let mut out = Vec::new();
    let mut d = Detector::default();
    d.feed(&s, &mut out);
    assert!(
        out.iter()
            .any(|e| matches!(e, Event::Frame { kind: 1, .. })),
        "{out:?}"
    );
}

#[test]
fn a_rejected_header_is_escaped_text_once_and_not_also_output() {
    let mut s = b"\x1b_NOTATAG!.....rest".to_vec();
    let mut d = Detector::default();
    let mut out = Vec::new();
    d.feed(&s, &mut out);
    d.finish(&mut out);
    assert_eq!(
        out,
        vec![
            Event::Escaped(b"NOTATAG!.....".to_vec()),
            Event::Output(b"rest".to_vec())
        ]
    );
    // The same stream in one-byte reads gives the same bytes in each role.
    let mut d = Detector::default();
    let mut out = Vec::new();
    for b in s.drain(..) {
        d.feed(&[b], &mut out);
    }
    d.finish(&mut out);
    let join = |want_escaped: bool| -> Vec<u8> {
        out.iter()
            .flat_map(|e| match (e, want_escaped) {
                (Event::Escaped(b), true) | (Event::Output(b), false) => b.clone(),
                _ => Vec::new(),
            })
            .collect()
    };
    assert_eq!(join(true), b"NOTATAG!.....");
    assert_eq!(join(false), b"rest");
}

const KITTY_QUERY: &[u8] = b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\";

/// Events after the bytes were fed, with the stream still open.
fn events_open(bytes: &[u8], step: usize) -> Vec<Event> {
    let mut d = Detector::default();
    let mut out = Vec::new();
    for chunk in bytes.chunks(step) {
        d.feed(chunk, &mut out);
    }
    out
}

fn events_of(bytes: &[u8], step: usize) -> Vec<Event> {
    let mut d = Detector::default();
    let mut out = Vec::new();
    for chunk in bytes.chunks(step) {
        d.feed(chunk, &mut out);
    }
    d.finish(&mut out);
    out
}

fn bytes_of(out: &[Event], want_escaped: bool) -> Vec<u8> {
    out.iter()
        .flat_map(|e| match (e, want_escaped) {
            (Event::Escaped(b), true) | (Event::Output(b), false) => b.clone(),
            _ => Vec::new(),
        })
        .collect()
}

#[test]
fn a_kitty_graphics_query_is_withheld_whole_and_shows_no_text() {
    let mut s = b"before ".to_vec();
    s.extend_from_slice(KITTY_QUERY);
    s.extend_from_slice(b" after");
    for step in [s.len(), 1, 3] {
        let out = events_of(&s, step);
        assert_eq!(bytes_of(&out, true), b"", "step {step}");
        assert_eq!(bytes_of(&out, false), b"before  after", "step {step}");
        assert!(!out.iter().any(|e| matches!(e, Event::Rejected(_))));
    }
}

#[test]
fn a_kitty_graphics_string_ended_by_the_c1_terminator_is_withheld() {
    let out = events_of(b"a\x1b_Gi=1,a=q;AAAA\x9cb", 1);
    assert_eq!(bytes_of(&out, true), b"");
    assert_eq!(bytes_of(&out, false), b"ab");
}

#[test]
fn a_frame_after_an_unterminated_kitty_string_is_still_found() {
    let mut s = b"\x1b_Gi=1,a=q;AAAA".to_vec();
    s.extend_from_slice(&frame(b"\x1b_", 0x86, b"xy"));
    for step in [s.len(), 1] {
        let out = events_of(&s, step);
        assert_eq!(bytes_of(&out, true), b"", "step {step}");
        assert_eq!(bytes_of(&out, false), b"", "step {step}");
        assert!(
            out.iter().any(|e| matches!(
                e,
                Event::Frame { kind: 0x86, payload } if payload == b"xy"
            )),
            "step {step}"
        );
    }
}

#[test]
fn an_unterminated_kitty_string_is_released_at_the_end_of_the_stream() {
    let out = events_of(b"\x1b_Gi=31,s=1,v=1,a=q;AAAAAAAA", 5);
    assert_eq!(bytes_of(&out, true), b"Gi=31,s=1,v=1");
    assert_eq!(bytes_of(&out, false), b",a=q;AAAAAAAA");
}

#[test]
fn a_kitty_string_longer_than_the_limit_does_not_hold_output() {
    let mut s = b"\x1b_G".to_vec();
    s.extend(std::iter::repeat_n(b'A', 9000));
    s.extend_from_slice(b"visible");
    // Checked with the stream still open, so the end of the stream cannot be
    // what releases it.
    let out = events_open(&s, 100);
    assert!(printed(&out, b"").contains("visible"));
}

#[test]
fn a_wrong_tag_after_the_apc_introducer_is_still_shown() {
    // Only the Kitty graphics string is withheld whole; any other malformed
    // candidate keeps the escaped header.
    let out = events_of(b"\x1b_NOTATAG!.....rest", 1);
    assert_eq!(bytes_of(&out, true), b"NOTATAG!.....");
}

#[test]
fn a_full_protocol_sized_kitty_chunk_is_withheld_whole() {
    // The largest chunk Kitty allows: 4096 bytes of encoded data after the
    // control keys.
    let mut s = b"\x1b_Gi=4294967295,I=4294967295,a=T,f=100,m=1,q=2,c=999,r=999;".to_vec();
    s.extend(std::iter::repeat_n(b'A', 4096));
    s.extend_from_slice(b"\x1b\\visible");
    for step in [s.len(), 1, 97] {
        let out = events_open(&s, step);
        assert_eq!(bytes_of(&out, true), b"", "step {step}");
        assert_eq!(bytes_of(&out, false), b"visible", "step {step}");
    }
}

#[test]
fn a_frame_that_starts_right_at_the_length_limit_is_still_found() {
    // The marker and filler fill the limit exactly; the next byte starts a
    // frame. Try each length around the limit.
    for filler in 5115..5125 {
        let mut s = b"\x1b_G".to_vec();
        s.extend(std::iter::repeat_n(b'A', filler));
        s.extend_from_slice(&frame(b"\x1b_", 0x86, b"xy"));
        for step in [s.len(), 1] {
            let out = events_of(&s, step);
            assert!(
                out.iter().any(|e| matches!(
                    e,
                    Event::Frame { kind: 0x86, payload } if payload == b"xy"
                )),
                "filler {filler} step {step}"
            );
        }
    }
}

#[test]
fn a_kitty_string_cut_off_by_another_escape_is_dropped_silently() {
    let out = events_open(b"a\x1b_Gi=1;AAAA\x1b[cb", 1);
    assert_eq!(bytes_of(&out, true), b"");
    assert_eq!(bytes_of(&out, false), b"a\x1b[cb");
}

#[test]
fn a_terminated_kitty_string_of_exactly_the_limit_is_withheld() {
    // The marker byte and the filler make the string 5120 bytes at filler 5119.
    for filler in [5117, 5118, 5119] {
        let mut s = b"\x1b_G".to_vec();
        s.extend(std::iter::repeat_n(b'A', filler));
        s.extend_from_slice(b"\x1b\\visible");
        let out = events_open(&s, 1);
        assert_eq!(bytes_of(&out, true), b"", "filler {filler}");
        assert_eq!(bytes_of(&out, false), b"visible", "filler {filler}");
    }
}
