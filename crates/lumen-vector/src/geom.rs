//! Points, line segments, the block size and pixel rectangles.
//!
//! Block space has its origin at the top-left corner of the block, x to the
//! right and y down, in pixels held as [`Fx`].

use crate::fixed::Fx;

/// A point in block space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Point {
    /// Horizontal position.
    pub x: Fx,
    /// Vertical position, down.
    pub y: Fx,
}

impl Point {
    /// The point at `(x, y)`.
    #[must_use]
    pub const fn new(x: Fx, y: Fx) -> Point {
        Point { x, y }
    }

    /// The point at whole pixels `(x, y)`, saturated into range.
    #[must_use]
    pub const fn px(x: i32, y: i32) -> Point {
        Point {
            x: Fx::from_px(x),
            y: Fx::from_px(y),
        }
    }
}

/// A directed line segment: one edge of a filled outline.
///
/// The direction carries the winding: a segment going down (`p1.y > p0.y`)
/// adds +1 to the winding number of the points to its right, and one going up
/// adds -1. What a rasterizer receives from [`crate::clip::clip`] always lies
/// inside the block (see there).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Segment {
    /// Start.
    pub p0: Point,
    /// End.
    pub p1: Point,
}

impl Segment {
    /// The segment from `p0` to `p1`.
    #[must_use]
    pub const fn new(p0: Point, p1: Point) -> Segment {
        Segment { p0, p1 }
    }

    /// `+1` when the segment goes down, `-1` when it goes up, `0` when level.
    #[must_use]
    pub fn winding(&self) -> i32 {
        (self.p1.y.raw() - self.p0.y.raw()).signum()
    }
}

/// The largest block width or height in pixels.
///
/// Reason: twice the width of an 8K display (7680 px), so a block can cover
/// any screen made today at 2x. It keeps the block 64 times inside the
/// coordinate range, so a rasterizer can sum a row of 8-bit-squared coverage
/// (`width * 2^16`, at most 2^30) in an `i32`, and a whole-block surface at
/// 4 bytes a pixel is at most 1 GiB, which admission's byte budget bounds far
/// below that.
pub const MAX_SIDE_PX: u32 = 16_384;

/// The size of a block in whole pixels: the always-on clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Size {
    width: u32,
    height: u32,
}

/// A block size that was zero or above [`MAX_SIDE_PX`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadSize;

impl std::fmt::Display for BadSize {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "a block side must be from 1 to {MAX_SIDE_PX} pixels")
    }
}

impl std::error::Error for BadSize {}

impl Size {
    /// A block of `width` by `height` pixels.
    ///
    /// # Errors
    ///
    /// [`BadSize`] when a side is zero or above [`MAX_SIDE_PX`].
    pub fn new(width: u32, height: u32) -> Result<Size, BadSize> {
        if (1..=MAX_SIDE_PX).contains(&width) && (1..=MAX_SIDE_PX).contains(&height) {
            Ok(Size { width, height })
        } else {
            Err(BadSize)
        }
    }

    /// Width in pixels.
    #[must_use]
    pub const fn width(self) -> u32 {
        self.width
    }

    /// Height in pixels.
    #[must_use]
    pub const fn height(self) -> u32 {
        self.height
    }

    /// Number of pixels, `width * height` (at most 2^28).
    #[must_use]
    pub fn pixels(self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    /// Right edge as a coordinate.
    #[must_use]
    pub fn right(self) -> Fx {
        Fx::from_px(i32::try_from(self.width).unwrap_or(i32::MAX))
    }

    /// Bottom edge as a coordinate.
    #[must_use]
    pub fn bottom(self) -> Fx {
        Fx::from_px(i32::try_from(self.height).unwrap_or(i32::MAX))
    }

    /// The whole block as a pixel rectangle.
    #[must_use]
    pub const fn rect(self) -> PixelRect {
        PixelRect {
            x0: 0,
            y0: 0,
            x1: self.width,
            y1: self.height,
        }
    }
}

/// A rectangle of whole pixels, `x0..x1` by `y0..y1` (end exclusive): what a
/// fill touched, for damage tracking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PixelRect {
    /// Left column.
    pub x0: u32,
    /// Top row.
    pub y0: u32,
    /// One past the right column.
    pub x1: u32,
    /// One past the bottom row.
    pub y1: u32,
}

impl PixelRect {
    /// True when the rectangle holds no pixel.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    /// The smallest rectangle holding both (an empty one holds nothing).
    #[must_use]
    pub fn union(self, other: PixelRect) -> PixelRect {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        PixelRect {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }
}
