//! Tests of the vector frame wire format.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::default_trait_access
)]

use lumen_vector_wire::{
    Action, COORD_LIMIT, Cap, CellRect, Draw, El, Frame, Join, MAX_ALT, MAX_OPS, Paint, Place, Pt,
    Put, Rule, Stop, Stroke, WireError, decode, encode,
};

fn pt(x: i32, y: i32) -> Pt {
    Pt {
        x: x * 256,
        y: y * 256,
    }
}

fn chart() -> Frame {
    let area = vec![
        El::Move(pt(0, 40)),
        El::Line(pt(10, 10)),
        El::Quad(pt(20, 0), pt(30, 20)),
        El::Cubic(pt(40, 30), pt(50, 5), pt(60, 40)),
        El::Close,
    ];
    let g = Paint::Linear {
        p0: pt(0, 0),
        p1: pt(0, 40),
        stops: vec![
            Stop {
                offset: 0,
                rgba: [255, 80, 0, 255],
            },
            Stop {
                offset: 65535,
                rgba: [40, 0, 90, 0],
            },
        ],
    };
    let ops = vec![
        Draw::Fill {
            path: area.clone(),
            rule: Rule::NonZero,
            paint: g,
        },
        Draw::Stroke {
            path: area,
            stroke: Stroke {
                width: 512,
                join: Join::Round,
                cap: Cap::Round,
                miter_limit: 1024,
            },
            paint: Paint::Solid([1, 2, 3, 4]),
        },
    ];
    Frame {
        id: 7,
        action: Action::Put(Put {
            place: Place::Grid,
            cells: CellRect {
                col: 3,
                row: 4,
                cols: 8,
                rows: 2,
            },
            size_px: (64, 40),
            alt: "cpu 80%".into(),
            ops,
        }),
    }
}

#[test]
fn a_frame_round_trips() {
    let f = chart();
    let bytes = encode(&f).unwrap();
    assert_eq!(decode(&bytes).unwrap(), f);
    let del = Frame {
        id: 9,
        action: Action::Delete,
    };
    assert_eq!(decode(&encode(&del).unwrap()).unwrap(), del);
}

#[test]
fn every_truncation_and_extension_is_refused_without_panic() {
    let bytes = encode(&chart()).unwrap();
    for n in 0..bytes.len() {
        assert!(decode(&bytes[..n]).is_err(), "prefix {n}");
    }
    let mut longer = bytes;
    longer.push(0);
    assert_eq!(decode(&longer), Err(WireError::Trailing));
}

#[test]
fn every_single_byte_change_decodes_or_is_refused() {
    let bytes = encode(&chart()).unwrap();
    for i in 0..bytes.len() {
        for v in [0u8, 1, 0x7f, 0x80, 0xff] {
            let mut b = bytes.clone();
            b[i] = v;
            let _ = decode(&b);
        }
    }
}

#[test]
fn unknown_tags_are_refused() {
    let mut b = encode(&chart()).unwrap();
    b[0] = 9;
    assert_eq!(decode(&b), Err(WireError::Tag));
    let mut b = encode(&chart()).unwrap();
    b[5] = 2; // place
    assert_eq!(decode(&b), Err(WireError::Tag));
}

fn put_with(f: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut b = vec![1];
    b.extend_from_slice(&1u32.to_be_bytes());
    b.push(0); // flow
    for v in [0u16, 0, 1, 1, 8, 8, 0] {
        // col, row, cols, rows, width, height, alt length
        b.extend_from_slice(&v.to_be_bytes());
    }
    f(&mut b);
    b
}

#[test]
fn counts_beyond_the_bytes_or_the_caps_are_refused_before_allocating() {
    let huge = put_with(|b| b.extend_from_slice(&u16::MAX.to_be_bytes()));
    assert_eq!(decode(&huge), Err(WireError::Count));
    let over = put_with(|b| {
        b.extend_from_slice(&u16::try_from(MAX_OPS + 1).unwrap().to_be_bytes());
        b.extend(std::iter::repeat_n(0u8, 8 * (MAX_OPS + 1)));
    });
    assert_eq!(decode(&over), Err(WireError::Count));
    // One op that claims 65535 elements in a few bytes.
    let els = put_with(|b| {
        b.extend_from_slice(&[0, 1, 1, 0, 0, 0, 0, 0, 0xff, 0xff]);
    });
    assert_eq!(decode(&els), Err(WireError::Count));
}

#[test]
fn out_of_range_coordinates_are_refused_not_clamped() {
    let b = put_with(|b| {
        b.extend_from_slice(&[0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 1, 0]);
        b.extend_from_slice(&i32::MAX.to_be_bytes());
        b.extend_from_slice(&0i32.to_be_bytes());
    });
    assert_eq!(decode(&b), Err(WireError::Range));
}

#[test]
fn sizes_and_alt_text_are_checked() {
    let mut f = chart();
    if let Action::Put(p) = &mut f.action {
        p.alt = "x".repeat(MAX_ALT + 1);
    }
    assert!(encode(&f).is_err());
    let mut b = encode(&chart()).unwrap();
    b[11] = 0;
    b[12] = 0; // zero cols
    assert_eq!(decode(&b), Err(WireError::Size));
    let mut c = put_with(|_| {});
    let n = c.len();
    c[n - 1] = 1; // alt length 1
    c.push(0x1b);
    c.extend_from_slice(&[0, 0]);
    assert_eq!(decode(&c), Err(WireError::Alt));
    // Flow drawings sit at 0,0.
    let mut flow = encode(&chart()).unwrap();
    flow[5] = 0;
    assert_eq!(decode(&flow), Err(WireError::Size));
}

#[test]
fn gradient_stops_must_ascend_and_fit() {
    let mut b = encode(&chart()).unwrap();
    // Raise the first stop's offset above the second's.
    let pos = b.windows(4).position(|w| w == [255, 80, 0, 255]).unwrap();
    b[pos - 2] = 0xff;
    b[pos - 1] = 0xfe;
    let end = b.windows(4).position(|w| w == [40, 0, 90, 0]).unwrap();
    b[end - 2] = 0;
    b[end - 1] = 1;
    assert_eq!(decode(&b), Err(WireError::Value));
}

#[test]
fn the_golden_vectors_decode_as_named() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../conformance/vectors/vector-frames.txt"
    );
    let text = std::fs::read_to_string(path).unwrap();
    let mut seen = 0;
    for line in text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let mut f = line.split(' ');
        let (name, want, hex) = (f.next().unwrap(), f.next().unwrap(), f.next().unwrap());
        let bytes: Vec<u8> = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
            .collect();
        match (want, decode(&bytes)) {
            ("ok", Ok(frame)) => assert_eq!(encode(&frame).unwrap(), bytes, "{name}"),
            (e, Err(got)) => assert_eq!(format!("{got:?}"), e, "{name}"),
            (_, got) => assert!(got.is_err(), "{name}: {got:?}"),
        }
        seen += 1;
    }
    assert_eq!(seen, 7);
}

#[test]
fn the_coordinate_limit_is_exact_and_strokes_are_checked() {
    let mut f = chart();
    if let Action::Put(p) = &mut f.action {
        p.ops[0] = Draw::Fill {
            path: vec![El::Move(Pt {
                x: COORD_LIMIT,
                y: -COORD_LIMIT,
            })],
            rule: Rule::NonZero,
            paint: Paint::Solid([0; 4]),
        };
        p.ops.truncate(1);
    }
    let b = encode(&f).unwrap();
    assert_eq!(decode(&b).unwrap(), f);
    if let Action::Put(p) = &mut f.action {
        p.ops[0] = Draw::Fill {
            path: vec![El::Move(Pt {
                x: COORD_LIMIT + 1,
                y: 0,
            })],
            rule: Rule::NonZero,
            paint: Paint::Solid([0; 4]),
        };
    }
    assert_eq!(encode(&f), Err(WireError::Range));
    for (width, miter) in [(0, 256), (512, 255)] {
        let mut f = chart();
        if let Action::Put(p) = &mut f.action {
            p.ops[1] = Draw::Stroke {
                path: vec![],
                stroke: Stroke {
                    width,
                    join: Join::Miter,
                    cap: Cap::Butt,
                    miter_limit: miter,
                },
                paint: Paint::Solid([0; 4]),
            };
        }
        assert_eq!(encode(&f), Err(WireError::Value), "{width} {miter}");
    }
}

#[test]
fn a_query_and_its_reply_round_trip() {
    use lumen_vector_wire::{Capabilities, decode_capabilities, encode_capabilities};
    let q = Frame {
        id: 0,
        action: Action::Query,
    };
    assert_eq!(decode(&encode(&q).unwrap()).unwrap(), q);
    let caps = Capabilities::format(64, 120, 480);
    let bytes = encode_capabilities(&caps);
    assert_eq!(decode_capabilities(&bytes).unwrap(), caps);
    // A producer cannot send a reply, and a reply is not a frame to draw.
    assert_eq!(decode(&bytes), Err(WireError::Tag));
    for n in 0..bytes.len() {
        assert!(decode_capabilities(&bytes[..n]).is_err());
    }
}

mod envelope {
    use lumen_vector_wire::{
        Action, Capabilities, ENVELOPE_FIXED, ENVELOPE_HEADER, Frame, MAX_PAYLOAD, Scan, WireError,
        decode_capabilities, encode_capabilities, encode_envelope, encode_frame_envelope,
        scan_envelope,
    };

    fn query() -> Frame {
        Frame {
            id: 0,
            action: Action::Query,
        }
    }

    #[test]
    fn the_envelope_is_the_header_the_kind_the_length_and_the_payload() {
        let out = encode_frame_envelope(&query()).unwrap();
        let mut want = b"\x1b_\x8aLUMEN\x01\xf3\x86".to_vec();
        want.extend_from_slice(&[0, 0, 0, 5, 3, 0, 0, 0, 0]);
        assert_eq!(out, want);
        assert_eq!(&out[..ENVELOPE_HEADER.len()], &ENVELOPE_HEADER);
        assert_eq!(out.len(), ENVELOPE_FIXED + 5);
    }

    #[test]
    fn an_empty_payload_is_neither_wrapped_nor_found() {
        assert_eq!(encode_envelope(&[]), Err(WireError::Short));
        let mut empty = ENVELOPE_HEADER.to_vec();
        empty.push(0x86);
        empty.extend_from_slice(&[0, 0, 0, 0]);
        assert_eq!(scan_envelope(&empty), Scan::Skip(1));
    }

    #[test]
    fn a_largest_envelope_needs_the_documented_buffer_and_no_more() {
        let whole = encode_envelope(&vec![7; MAX_PAYLOAD]).unwrap();
        assert_eq!(whole.len(), ENVELOPE_FIXED + MAX_PAYLOAD);
        assert_eq!(scan_envelope(&whole[..whole.len() - 1]), Scan::Need);
        assert!(matches!(scan_envelope(&whole), Scan::Frame { .. }));
    }

    #[test]
    fn an_oversize_payload_is_not_wrapped() {
        assert_eq!(
            encode_envelope(&vec![0; MAX_PAYLOAD + 1]),
            Err(WireError::Count)
        );
        assert!(encode_envelope(&vec![0; MAX_PAYLOAD]).is_ok());
    }

    #[test]
    fn a_reply_is_found_among_typed_bytes_however_the_stream_is_cut() {
        let caps = Capabilities::format(64, 120, 480);
        let reply = encode_envelope(&encode_capabilities(&caps)).unwrap();
        let mut stream = b"ab".to_vec();
        stream.extend_from_slice(&reply);
        stream.extend_from_slice(b"\r");
        for cut in 0..=stream.len() {
            let mut buf = stream[..cut].to_vec();
            let mut found = None;
            loop {
                match scan_envelope(&buf) {
                    Scan::Need => break,
                    Scan::Skip(n) => {
                        buf.drain(..n);
                    }
                    Scan::Frame { consumed, payload } => {
                        found = Some(decode_capabilities(payload).unwrap());
                        buf.drain(..consumed);
                    }
                }
            }
            assert_eq!(found.is_some(), cut >= 2 + reply.len(), "cut {cut}");
            if let Some(c) = found {
                assert_eq!(c, caps);
            }
        }
    }

    #[test]
    fn other_frames_and_bad_lengths_are_skipped_without_waiting() {
        let mut other = ENVELOPE_HEADER.to_vec();
        other.push(0x85);
        other.extend_from_slice(&[0, 0, 0, 0]);
        assert_eq!(scan_envelope(&other), Scan::Skip(1));
        let mut huge = ENVELOPE_HEADER.to_vec();
        huge.push(0x86);
        huge.extend_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(scan_envelope(&huge), Scan::Skip(1));
        assert_eq!(scan_envelope(b"\x1b[A"), Scan::Skip(1));
        assert_eq!(scan_envelope(b"abc"), Scan::Skip(3));
        assert_eq!(scan_envelope(b""), Scan::Need);
    }

    #[test]
    fn two_envelopes_in_a_row_come_out_one_at_a_time() {
        let a = encode_frame_envelope(&query()).unwrap();
        let mut buf = a.clone();
        buf.extend_from_slice(&a);
        assert_eq!(
            scan_envelope(&buf),
            Scan::Frame {
                consumed: a.len(),
                payload: &a[ENVELOPE_FIXED..]
            }
        );
        let consumed = a.len();
        assert_eq!(scan_envelope(&buf[consumed..]), scan_envelope(&a));
    }
}
