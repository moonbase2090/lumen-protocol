//! Vector drawing for terminal blocks, with the safety limits built in.
//!
//! A block's drawing arrives as a [`DisplayList`]: numbers only, already
//! decoded (nothing here parses a string). It is costed and admitted whole
//! before anything is drawn, kept, and redrawn when the block is resized.
//!
//! The pipeline, every stage std only and integer:
//!
//! 1. [`fixed`]: every coordinate is an [`Fx`], 24.8 fixed point in a range
//!    whose sums and products cannot overflow the wider types used for them.
//!    Floats come in only through a checked conversion.
//! 2. [`flatten`]: curves become line segments at a bounded tolerance, in a
//!    number of pieces known in advance ([`flatten::fill_segment_bound`]), so
//!    the cost charged is the cost paid.
//! 3. [`clip`]: segments are clipped to the block, once, in shared code, so a
//!    rasterizer only ever sees in-bounds input.
//!    Strokes are first expanded into outlines by [`stroke`], so rasterizers
//!    only ever fill.
//! 4. [`raster`]: a [`Rasterizer`] turns segments into coverage, to one
//!    definition of coverage shared by every implementation.
//!    [`dense::Dense`] is the dense accumulation-buffer one.
//! 5. [`paint`]: coverage is shaded and blended onto a premultiplied RGBA8
//!    [`Surface`], and the touched rectangle is reported for damage tracking.
//!
//! Text, string parsing, readback, whole-region blends and boolean path
//! operations are out of scope by design.

#![forbid(unsafe_code)]
// Geometry formulas read best with their usual one-letter names.
#![allow(clippy::many_single_char_names)]

pub mod admission;
pub mod caps;
pub mod clip;
pub mod dense;
pub mod draw;
pub mod fixed;
pub mod flatten;
pub mod geom;
pub mod host;
pub mod list;
pub mod paint;
pub mod raster;
mod reach;
pub mod sparse;
pub mod stroke;
pub mod tile;
pub mod wire;

pub use draw::{Prepared, Scratch, draw};
pub use fixed::Fx;
pub use geom::{PixelRect, Point, Segment, Size};
pub use list::{
    Cap, DisplayList, FillRule, Gradient, Join, Op, Paint, Path, PathEl, Rgba8, Stop, StrokeStyle,
};
pub use paint::{PaintSink, Surface};
pub use raster::{CoverageSink, RasterError, Rasterizer};
