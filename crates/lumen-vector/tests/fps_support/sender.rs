//! The drawing the 60 frames a second sender replaces every frame, built with the real
//! wire encoder.
//!
//! A gradient area chart under a moving line, with the put's sequence number drawn as 16
//! black or white squares along the bottom, so a capture of the screen can be read back
//! frame by frame. The same code makes the bytes for the example and for the tests, so
//! what the tests check is what the sender sends.

#![allow(dead_code)]

use lumen_vector::wire::{Action, CellRect, Frame, Place, Put, encode, ops_from_list};
use lumen_vector::{
    Cap, DisplayList, FillRule, Fx, Gradient, Join, Op, Paint, Path, Point, Rgba8, Size, Stop,
    StrokeStyle,
};

/// The drawing's id in its producer.
pub const DRAWING_ID: u32 = 1;
/// The drawing's size in pixels, and in cells at 8 by 16 pixels each.
pub const WIDTH_PX: u16 = 640;
pub const HEIGHT_PX: u16 = 192;
pub const COLS: u16 = 80;
pub const ROWS: u16 = 12;
/// The height of the strip of squares that carries the sequence number.
const STRIP_PX: i32 = 16;
/// Bits in the sequence number the squares carry.
pub const SEQ_BITS: u32 = 16;
/// Points along the chart's line.
const POINTS: i32 = 160;

/// A triangle wave of period 256 and height 0..=127, from integers only.
fn tri(x: i32) -> i32 {
    let m = x.rem_euclid(256);
    if m < 128 { m } else { 255 - m }
}

fn px_y(y: i32) -> Fx {
    Fx::from_px(y)
}

/// The chart's line at put `seq`: two triangle waves, moving a little each frame.
fn line_y(i: i32, seq: u64) -> i32 {
    let t = i32::try_from(seq % 1024).unwrap_or(0);
    let plot_top = 12;
    let plot = i32::from(HEIGHT_PX) - STRIP_PX - 2 * plot_top;
    let v = i32::midpoint(tri(i * 5 + t * 3), tri(i * 2 - t * 5));
    plot_top + plot - v * plot / 127
}

fn line_path(seq: u64) -> Path {
    let mut p = Path::new();
    for i in 0..=POINTS {
        let pt = Point::new(Fx::from_px(i * 4), px_y(line_y(i, seq)));
        if i == 0 {
            p.move_to(pt);
        } else {
            p.line_to(pt);
        }
    }
    p
}

fn area_path(seq: u64) -> Path {
    let floor = i32::from(HEIGHT_PX) - STRIP_PX;
    let mut p = line_path(seq);
    p.line_to(Point::px(POINTS * 4, floor));
    p.line_to(Point::px(0, floor));
    p.close();
    p
}

fn square(i: u32) -> Path {
    let mut p = Path::new();
    let x = i32::try_from(i).unwrap_or(0) * STRIP_PX;
    p.rect(
        Fx::from_px(x),
        Fx::from_px(i32::from(HEIGHT_PX) - STRIP_PX),
        Fx::from_px(STRIP_PX),
        Fx::from_px(STRIP_PX),
    );
    p
}

/// The display list for put `seq`. `None` only if a corpus constant were invalid.
fn list(seq: u64) -> Option<DisplayList> {
    let size = Size::new(u32::from(WIDTH_PX), u32::from(HEIGHT_PX)).ok()?;
    let fade = Gradient::new(
        Point::px(0, 0),
        Point::px(0, i32::from(HEIGHT_PX) - STRIP_PX),
        &[
            Stop {
                offset: 0,
                color: Rgba8::new(255, 94, 98, 255),
            },
            Stop {
                offset: 32768,
                color: Rgba8::new(120, 60, 200, 200),
            },
            Stop {
                offset: 65535,
                color: Rgba8::new(20, 30, 90, 40),
            },
        ],
    )
    .ok()?;
    let style = StrokeStyle::new(Fx::from_px(2), Join::Round, Fx::from_px(4), Cap::Round).ok()?;
    let mut ops = vec![
        Op::Fill {
            path: area_path(seq),
            rule: FillRule::default(),
            paint: Paint::Linear(fade),
        },
        Op::Stroke {
            path: line_path(seq),
            style,
            paint: Paint::Solid(Rgba8::new(255, 255, 255, 255)),
        },
    ];
    // The most significant bit first, so a reader scans left to right.
    for i in 0..SEQ_BITS {
        let bit = (seq >> (SEQ_BITS - 1 - i)) & 1;
        let value = if bit == 1 { 255 } else { 0 };
        ops.push(Op::Fill {
            path: square(i),
            rule: FillRule::default(),
            paint: Paint::Solid(Rgba8::new(value, value, value, 255)),
        });
    }
    Some(DisplayList::new(size, ops))
}

/// Where the drawing sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    /// In the scrolling output.
    Flow,
    /// At a cell of the full-screen grid.
    Grid,
}

/// The payload of put `seq` (starting at 1): what `lumen_vector::wire::decode` takes.
#[must_use]
pub fn payload(seq: u64, at: Where) -> Option<Vec<u8>> {
    let (place, col, row) = match at {
        Where::Flow => (Place::Flow, 0, 0),
        Where::Grid => (Place::Grid, 2, 2),
    };
    let list = list(seq)?;
    let frame = Frame {
        id: DRAWING_ID,
        action: Action::Put(Put {
            place,
            cells: CellRect {
                col,
                row,
                cols: COLS,
                rows: ROWS,
            },
            size_px: (WIDTH_PX, HEIGHT_PX),
            alt: String::from("A gradient chart redrawn every frame"),
            ops: ops_from_list(&list),
        }),
    };
    encode(&frame).ok()
}

/// The start of every Track 0 frame: the escape, then the tag (`FRAME_HEADER` in the
/// terminal's emitter). This crate cannot depend on the terminal without changing the
/// decoder's build identity, so the bytes are repeated here and the terminal's own tests
/// feed them back through its parser (see the proof notes).
pub const FRAME_HEADER: &[u8] = b"\x1b_\x8aLUMEN\x01\xf3";
/// The frame kind of a vector drawing (`KIND_VECTOR`).
pub const KIND_VECTOR: u8 = 0x86;
/// The most a frame's payload may carry (`MAX_VECTOR_PAYLOAD`).
pub const MAX_PAYLOAD: usize = 65_536;

/// The put's whole Track 0 frame: the header, kind 0x86, a big-endian length and the
/// payload the real wire encoder made.
#[must_use]
pub fn frame_bytes(seq: u64, at: Where) -> Option<Vec<u8>> {
    let body = payload(seq, at)?;
    let mut v = FRAME_HEADER.to_vec();
    v.push(KIND_VECTOR);
    v.extend_from_slice(&u32::try_from(body.len()).ok()?.to_be_bytes());
    v.extend_from_slice(&body);
    Some(v)
}
