//! The vector frame's wire format ([`lumen_vector_wire`]) and its bridge to a
//! [`DisplayList`].
//!
//! The decoder and encoder live in their own crate so a producer builds the
//! same bytes with the same code on an older toolchain. This module re-exports
//! it and turns a decoded [`Put`] into the list the host admits ([`to_list`]),
//! and a list into ops to send ([`ops_from_list`]).

pub use lumen_vector_wire::*;

use crate::fixed::Fx;
use crate::geom::{Point, Size};
use crate::list::{self, DisplayList, Gradient, Op, Path, PathEl, Rgba8, StrokeStyle};

fn pt(p: Pt) -> Point {
    Point::new(Fx::from_raw(p.x), Fx::from_raw(p.y))
}

fn from_pt(p: Point) -> Pt {
    Pt {
        x: p.x.raw(),
        y: p.y.raw(),
    }
}

fn rgba(c: [u8; 4]) -> Rgba8 {
    Rgba8::new(c[0], c[1], c[2], c[3])
}

fn paint(p: &Paint) -> Result<list::Paint, WireError> {
    Ok(match p {
        Paint::Solid(c) => list::Paint::Solid(rgba(*c)),
        Paint::Linear { p0, p1, stops } => {
            let stops: Vec<list::Stop> = stops
                .iter()
                .map(|s| list::Stop {
                    offset: s.offset,
                    color: rgba(s.rgba),
                })
                .collect();
            list::Paint::Linear(
                Gradient::new(pt(*p0), pt(*p1), &stops).map_err(|_| WireError::Value)?,
            )
        }
    })
}

fn path(els: &[El]) -> Path {
    let mut out = Path::new();
    for el in els {
        match *el {
            El::Move(p) => out.move_to(pt(p)),
            El::Line(p) => out.line_to(pt(p)),
            El::Quad(c, p) => out.quad_to(pt(c), pt(p)),
            El::Cubic(c1, c2, p) => out.cubic_to(pt(c1), pt(c2), pt(p)),
            El::Close => out.close(),
        }
    }
    out
}

/// The display list of a decoded put, at the pixel size the producer declared.
///
/// # Errors
///
/// [`WireError::Size`] or [`WireError::Value`] for a value the decoder lets
/// through but the list refuses; a decoded frame never gives either.
pub fn to_list(put: &Put) -> Result<DisplayList, WireError> {
    let size = Size::new(u32::from(put.size_px.0), u32::from(put.size_px.1))
        .map_err(|_| WireError::Size)?;
    let mut ops = Vec::with_capacity(put.ops.len());
    for draw in &put.ops {
        ops.push(match draw {
            Draw::Fill {
                path: els,
                rule,
                paint: p,
            } => Op::Fill {
                path: path(els),
                rule: match rule {
                    Rule::NonZero => list::FillRule::NonZero,
                    Rule::EvenOdd => list::FillRule::EvenOdd,
                },
                paint: paint(p)?,
            },
            Draw::Stroke {
                path: els,
                stroke,
                paint: p,
            } => Op::Stroke {
                path: path(els),
                style: StrokeStyle::new(
                    Fx::from_raw(stroke.width),
                    match stroke.join {
                        Join::Miter => list::Join::Miter,
                        Join::Round => list::Join::Round,
                        Join::Bevel => list::Join::Bevel,
                    },
                    Fx::from_raw(stroke.miter_limit),
                    match stroke.cap {
                        Cap::Butt => list::Cap::Butt,
                        Cap::Round => list::Cap::Round,
                        Cap::Square => list::Cap::Square,
                    },
                )
                .map_err(|_| WireError::Value)?,
                paint: paint(p)?,
            },
        });
    }
    Ok(DisplayList::new(size, ops))
}

fn wire_paint(p: &list::Paint) -> Paint {
    match p {
        list::Paint::Solid(c) => Paint::Solid([c.r, c.g, c.b, c.a]),
        list::Paint::Linear(g) => Paint::Linear {
            p0: from_pt(g.p0()),
            p1: from_pt(g.p1()),
            stops: g
                .stops()
                .iter()
                .map(|s| Stop {
                    offset: s.offset,
                    rgba: [s.color.r, s.color.g, s.color.b, s.color.a],
                })
                .collect(),
        },
    }
}

fn wire_path(p: &Path) -> Vec<El> {
    p.elements()
        .iter()
        .map(|el| match *el {
            PathEl::MoveTo(a) => El::Move(from_pt(a)),
            PathEl::LineTo(a) => El::Line(from_pt(a)),
            PathEl::QuadTo(c, a) => El::Quad(from_pt(c), from_pt(a)),
            PathEl::CubicTo(c1, c2, a) => El::Cubic(from_pt(c1), from_pt(c2), from_pt(a)),
            PathEl::Close => El::Close,
        })
        .collect()
}

/// The ops of a display list as wire ops, for a producer that builds its
/// drawing with this crate.
#[must_use]
pub fn ops_from_list(list: &DisplayList) -> Vec<Draw> {
    list.ops()
        .iter()
        .map(|op| match op {
            Op::Fill { path, rule, paint } => Draw::Fill {
                path: wire_path(path),
                rule: match rule {
                    list::FillRule::NonZero => Rule::NonZero,
                    list::FillRule::EvenOdd => Rule::EvenOdd,
                },
                paint: wire_paint(paint),
            },
            Op::Stroke { path, style, paint } => Draw::Stroke {
                path: wire_path(path),
                stroke: Stroke {
                    width: style.width().raw(),
                    join: match style.join() {
                        list::Join::Miter => Join::Miter,
                        list::Join::Round => Join::Round,
                        list::Join::Bevel => Join::Bevel,
                    },
                    cap: match style.cap() {
                        list::Cap::Butt => Cap::Butt,
                        list::Cap::Round => Cap::Round,
                        list::Cap::Square => Cap::Square,
                    },
                    miter_limit: style.miter_limit().raw(),
                },
                paint: wire_paint(paint),
            },
        })
        .collect()
}
