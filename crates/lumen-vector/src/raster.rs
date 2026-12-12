//! The interface a rasterizer implements.
//!
//! A rasterizer turns clipped, flattened segments into coverage. It only ever
//! fills: curves are flattened and strokes expanded into outlines in shared
//! code before it is called, and painting is shared too ([`crate::paint`]), so
//! two rasterizers can be compared on exactly the same input and output.
//!
//! # Input
//!
//! The segments come from [`crate::clip::clip`] and so lie inside the block:
//! `0 <= x <= width`, `0 <= y <= height`, none level. A rasterizer may rely on
//! that for its indexing, but must not panic if it does not hold; it may
//! return [`RasterError`] instead.
//!
//! # Coverage
//!
//! For pixel `(x, y)`, the square `[x, x + 1) × [y, y + 1)`:
//!
//! 1. The winding number `w(p)` of a point is the signed count of segments
//!    crossing a ray from `p` to the left (down-going +1, up-going -1).
//! 2. The pixel's winding area `A` is the integral of `w` over its square:
//!    each part of the square counted by its winding.
//! 3. The fill rule maps `A` to a coverage `a` from 0 to 1: non-zero
//!    `min(|A|, 1)`; even-odd `|A|` folded into a triangle wave (`t = |A| mod
//!    2`, then `a = t` if `t <= 1`, else `2 - t`).
//! 4. The 8-bit coverage is `round(255 · a)`, halves up.
//!
//! Where a pixel holds only winding 0 and one winding of ±1, `a` is the exact
//! area of the inside part of the square. That is every pixel of an outline
//! that does not overlap itself. Where windings mix inside one pixel (at a
//! crossing, or along an edge drawn twice), `a` is what accumulating signed
//! area gives, not the exact inside area. A pixel half at winding 2 and half
//! at 0 has `a = 1`, where its inside area is one half.
//!
//! A rasterizer must be within one 8-bit step of this in every pixel. The
//! golden images are drawn by an independent reference
//! (`tests/support/reference.rs`) and compared with that one-step allowance.
//!
//! # Output
//!
//! Coverage goes to a [`CoverageSink`] as horizontal spans. Each pixel is sent
//! at most once per fill; pixels with no coverage may be left out. Spans lie
//! inside the block.

use std::ops::Range;

use crate::geom::{Segment, Size};
use crate::list::FillRule;

/// Receives the coverage of one fill.
pub trait CoverageSink {
    /// Pixels `x .. x + coverage.len()` of row `y` have these coverages.
    fn span(&mut self, y: u32, x: u32, coverage: &[u8]);
}

/// A rasterizer could not fill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RasterError {
    /// A segment was outside the block or level, against the input contract.
    BadInput,
    /// Working memory could not be had within what admission charged.
    OutOfScratch,
}

impl std::fmt::Display for RasterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RasterError::BadInput => f.write_str("a segment broke the rasterizer input contract"),
            RasterError::OutOfScratch => {
                f.write_str("the rasterizer needed more working memory than was charged")
            }
        }
    }
}

impl std::error::Error for RasterError {}

/// A scan converter from segments to coverage.
pub trait Rasterizer {
    /// Most working memory, in bytes, one [`Rasterizer::fill`] of `segments`
    /// segments in a block of `size` may hold at once. Admission charges this
    /// before anything is drawn, so it must be an upper bound and cheap to
    /// compute.
    fn scratch_bytes(&self, size: Size, segments: u64) -> u64;

    /// Fill the outline made of `segments` with `rule` in a block of `size`,
    /// sending the coverage to `sink`.
    ///
    /// # Errors
    ///
    /// [`RasterError`] when the input breaks the contract or the working
    /// memory would exceed [`Rasterizer::scratch_bytes`].
    fn fill(
        &mut self,
        size: Size,
        segments: &[Segment],
        rule: FillRule,
        sink: &mut dyn CoverageSink,
    ) -> Result<(), RasterError>;

    /// Most working memory one [`Rasterizer::fill_rows`] over `rows` may hold.
    /// The default is the whole-block figure, which is always enough; a
    /// rasterizer that overrides `fill_rows` may give the band's figure
    /// instead, as long as it covers what that call really uses.
    fn scratch_bytes_rows(&self, size: Size, segments: u64, rows: Range<u32>) -> u64 {
        let _ = rows;
        self.scratch_bytes(size, segments)
    }

    /// Like [`Rasterizer::fill`], but sends only the coverage of `rows` (a band
    /// of the block, which is still `size`). `segments` are clipped to the
    /// whole block as for `fill`, never cut at the band; they include at least
    /// every segment whose rows meet the band and may include others.
    ///
    /// The output must be byte for byte the rows `rows` of what `fill` sends
    /// for the same outline, so drawing in bands gives the same pixels as
    /// drawing the block at once. The default does exactly that by filling
    /// the block and dropping the other rows; an override may skip the work
    /// outside the band but must match it.
    ///
    /// # Errors
    ///
    /// As [`Rasterizer::fill`].
    fn fill_rows(
        &mut self,
        size: Size,
        segments: &[Segment],
        rule: FillRule,
        rows: Range<u32>,
        sink: &mut dyn CoverageSink,
    ) -> Result<(), RasterError> {
        let mut band = RowFilter { rows, sink };
        self.fill(size, segments, rule, &mut band)
    }
}

/// Passes on only the spans of some rows.
pub(crate) struct RowFilter<'a> {
    pub(crate) rows: Range<u32>,
    pub(crate) sink: &'a mut dyn CoverageSink,
}

impl CoverageSink for RowFilter<'_> {
    fn span(&mut self, y: u32, x: u32, coverage: &[u8]) {
        if self.rows.contains(&y) {
            self.sink.span(y, x, coverage);
        }
    }
}
