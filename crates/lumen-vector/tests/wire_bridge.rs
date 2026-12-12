//! The wire crate's frame and the display list it becomes.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use lumen_vector::wire::{Action, Frame, ops_from_list, to_list};
use lumen_vector::{Fx, geom::MAX_SIDE_PX};

fn golden() -> Frame {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../conformance/vectors/vector-frames.txt"
    );
    let text = std::fs::read_to_string(path).unwrap();
    let hex = text
        .lines()
        .find_map(|l| l.strip_prefix("put-gradient-chart ok "))
        .unwrap();
    let bytes: Vec<u8> = (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    lumen_vector_wire::decode(&bytes).unwrap()
}

#[test]
fn the_wire_limits_are_the_crates_limits() {
    assert_eq!(lumen_vector_wire::COORD_LIMIT, Fx::MAX.raw());
    assert_eq!(lumen_vector_wire::COORD_LIMIT, -Fx::MIN.raw());
    assert_eq!(u32::from(lumen_vector_wire::MAX_SIDE_PX), MAX_SIDE_PX);
    assert_eq!(lumen_vector_wire::MAX_STOPS, lumen_vector::list::MAX_STOPS);
    assert_eq!(lumen_vector_wire::ONE_PX, Fx::ONE.raw());
}

#[test]
fn a_decoded_put_becomes_a_list_and_back() {
    let Action::Put(put) = golden().action else {
        unreachable!()
    };
    let list = to_list(&put).unwrap();
    assert_eq!((list.size().width(), list.size().height()), (64, 40));
    assert_eq!(list.ops().len(), 2);
    assert_eq!(ops_from_list(&list), put.ops);
}
