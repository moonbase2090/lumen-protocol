//! What the 60 frames a second sender sends: real frames the wire decoder accepts,
//! admitted under the proposed limits, with the sequence readable.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

#[path = "fps_support/sender.rs"]
mod sender;

use lumen_vector::admission::{Limits, admit};
use lumen_vector::dense::Dense;
use lumen_vector::wire::{Action, decode, to_list};
use lumen_vector::{FillRule, Op, Paint};
use sender::{FRAME_HEADER, KIND_VECTOR, MAX_PAYLOAD, SEQ_BITS, Where, frame_bytes, payload};

/// The sequence number read back from the squares along the bottom of a put.
fn seq_from_squares(list: &lumen_vector::DisplayList) -> u64 {
    let squares: Vec<u64> = list
        .ops()
        .iter()
        .rev()
        .take(SEQ_BITS as usize)
        .map(|op| match op {
            Op::Fill {
                paint: Paint::Solid(c),
                rule: FillRule::NonZero,
                ..
            } => u64::from(c.r == 255),
            other => panic!("not a square: {other:?}"),
        })
        .collect();
    // `rev` gave the last square (the least significant bit) first.
    squares
        .iter()
        .enumerate()
        .fold(0, |acc, (i, bit)| acc | (bit << i))
}

#[test]
fn a_put_is_a_real_frame_that_decodes_and_carries_its_sequence() {
    for seq in [1_u64, 2, 255, 256, 4660, 65_535] {
        let bytes = frame_bytes(seq, Where::Grid).unwrap();
        assert!(bytes.starts_with(FRAME_HEADER));
        let at = FRAME_HEADER.len();
        assert_eq!(bytes[at], KIND_VECTOR);
        let len = u32::from_be_bytes(bytes[at + 1..at + 5].try_into().unwrap()) as usize;
        assert_eq!(bytes.len(), at + 5 + len);
        assert!(len <= MAX_PAYLOAD, "{len} bytes");
        let inner = &bytes[at + 5..];
        let frame = decode(inner).unwrap();
        let Action::Put(put) = frame.action else {
            panic!("not a put");
        };
        assert_eq!(seq_from_squares(&to_list(&put).unwrap()), seq);
    }
}

#[test]
fn each_put_differs_so_a_frame_that_was_not_replaced_shows() {
    let a = payload(10, Where::Flow).unwrap();
    let b = payload(11, Where::Flow).unwrap();
    assert_ne!(a, b);
    assert_eq!(payload(10, Where::Flow).unwrap(), a, "and it is repeatable");
}

#[test]
fn a_put_is_admitted_under_the_proposed_limits_and_is_a_gradient() {
    let bytes = payload(77, Where::Grid).unwrap();
    let Action::Put(put) = decode(&bytes).unwrap().action else {
        panic!("not a put");
    };
    let list = to_list(&put).unwrap();
    assert!(
        list.ops()
            .iter()
            .any(|op| matches!(op.paint(), Paint::Linear(_))),
        "the chart is a gradient"
    );
    let admitted = admit(&list, &Dense::new(), &Limits::proposed());
    assert!(admitted.is_ok(), "{admitted:?}");
}
