//! Drawing an admitted display list: flatten or stroke, clip, rasterize,
//! paint, op by op in paint order.
//!
//! [`draw`] does no admission itself. Call it only with a list admission has
//! accepted, with the rasterizer whose [`Rasterizer::scratch_bytes`] was
//! charged; it keeps its working vectors in a [`Scratch`] so a redraw reuses
//! them.

use crate::clip::clip;
use crate::fixed::Fx;
use crate::flatten::flatten_fill;
use std::ops::Range;

use crate::geom::{PixelRect, Segment, Size};
use crate::list::{DisplayList, FillRule, Op, Paint};
use crate::paint::{PaintSink, Surface};
use crate::raster::{RasterError, Rasterizer, RowFilter};
use crate::stroke::stroke;

/// Working vectors kept between draws.
#[derive(Debug, Default)]
pub struct Scratch {
    flat: Vec<Segment>,
    clipped: Vec<Segment>,
}

/// Draw `list` onto `surface` (which must be the list's size) with `raster`
/// at tolerance `tol`. Returns the rectangle of pixels painted, for damage
/// tracking.
///
/// # Errors
///
/// [`RasterError::BadInput`] when the surface is not the list's size, or any
/// error of the rasterizer; ops before it have been painted.
pub fn draw(
    list: &DisplayList,
    tol: Fx,
    raster: &mut dyn Rasterizer,
    surface: &mut Surface,
    scratch: &mut Scratch,
) -> Result<PixelRect, RasterError> {
    let size = list.size();
    if surface.size() != size {
        return Err(RasterError::BadInput);
    }
    let mut damage = PixelRect::default();
    for op in list.ops() {
        scratch.flat.clear();
        scratch.clipped.clear();
        let rule = match op {
            Op::Fill { path, rule, .. } => {
                flatten_fill(path, tol, &mut scratch.flat);
                *rule
            }
            Op::Stroke { path, style, .. } => {
                stroke(path, style, tol, &mut scratch.flat);
                FillRule::NonZero
            }
        };
        clip(size, &scratch.flat, &mut scratch.clipped);
        let mut sink = PaintSink::new(surface, op.paint());
        raster.fill(size, &scratch.clipped, rule, &mut sink)?;
        damage = damage.union(sink.damage());
    }
    Ok(damage)
}

/// One op made ready to draw: where its outline is in [`Prepared`], its rule
/// and its paint.
#[derive(Clone, Debug)]
struct PreparedOp {
    segments: Range<usize>,
    rule: FillRule,
    paint: Paint,
}

/// A list flattened, stroked and clipped once, to be drawn in bands of rows
/// over several frames (a list too large for one frame is drawn off the render
/// thread a band at a time).
///
/// Every op's outline is kept, clipped to the whole block and never cut at a
/// band, so the pixels drawn in bands are the pixels [`draw`] gives.
///
/// What admission must charge for a banded draw, which [`draw`] does not need:
///
/// - **Memory**: every op's clipped outline at once, plus the largest op's
///   outline before the clip and the largest op's share of one band.
///   [`Prepared::bytes_bound`] gives an upper bound from counts admission
///   already has; [`Prepared::held_bytes`] is what a prepared list holds.
/// - **Rasterizer memory**: [`Rasterizer::scratch_bytes_rows`] for the tallest
///   band and the largest op's clipped segments. `draw_rows` never asks for it;
///   the caller charges it before the first band.
/// - **Work**: each band looks at every op's segments again, so a list drawn
///   in `n` bands costs `n` passes over the outline on top of the rasterizing.
///   A scheduler sets a least band height (or a most band count) so a list
///   cannot be cut into bands thin enough to make that pass dominate.
///
/// The contract for a scheduler: one band height per list, chosen before the
/// first band (the last band may be shorter), so a rasterizer's working memory
/// for the tallest band is charged once.
#[derive(Clone, Debug, Default)]
pub struct Prepared {
    size: Option<Size>,
    segments: Vec<Segment>,
    ops: Vec<PreparedOp>,
    flat: Vec<Segment>,
    band: Vec<Segment>,
}

impl Prepared {
    /// Make `list` ready to draw at tolerance `tol`, reusing this value's
    /// vectors.
    pub fn prepare(&mut self, list: &DisplayList, tol: Fx) {
        self.size = Some(list.size());
        self.segments.clear();
        self.ops.clear();
        let (mut most_flat, mut most_clipped) = (0, 0);
        for op in list.ops() {
            self.flat.clear();
            let rule = match op {
                Op::Fill { path, rule, .. } => {
                    flatten_fill(path, tol, &mut self.flat);
                    *rule
                }
                Op::Stroke { path, style, .. } => {
                    stroke(path, style, tol, &mut self.flat);
                    FillRule::NonZero
                }
            };
            let start = self.segments.len();
            clip(list.size(), &self.flat, &mut self.segments);
            most_flat = most_flat.max(self.flat.len());
            most_clipped = most_clipped.max(self.segments.len() - start);
            self.ops.push(PreparedOp {
                segments: start..self.segments.len(),
                rule,
                paint: *op.paint(),
            });
        }
        // Vectors kept from a larger list are given back, so what this value
        // holds stays within [`Prepared::bytes_bound`] for this list.
        self.band.clear();
        self.segments.shrink_to(2 * self.segments.len());
        self.ops.shrink_to(2 * self.ops.len());
        self.flat.shrink_to(2 * most_flat);
        self.band.shrink_to(2 * most_clipped);
        // A band holds at most one op's clipped segments, so drawing never
        // allocates.
        self.band.reserve_exact(most_clipped);
    }

    /// The segments held for all ops.
    #[must_use]
    pub fn segment_count(&self) -> usize {
        self.segments.len()
    }

    /// Bytes this value holds now: the capacity of its vectors.
    #[must_use]
    pub fn held_bytes(&self) -> u64 {
        let seg = std::mem::size_of::<Segment>();
        let op = std::mem::size_of::<PreparedOp>();
        let bytes = (self.segments.capacity() + self.flat.capacity() + self.band.capacity())
            .saturating_mul(seg)
            .saturating_add(self.ops.capacity().saturating_mul(op));
        u64::try_from(bytes).unwrap_or(u64::MAX)
    }

    /// An upper bound on [`Prepared::held_bytes`] after preparing a list of
    /// `ops` ops that clip to `clipped` segments in all, whose largest op has
    /// at most `op_flat` segments before the clip and `op_clipped` after.
    ///
    /// A vector may grow to twice what it holds, and its first allocation
    /// may be larger than that, so each vector is charged for twice its count
    /// or [`Prepared::MIN_SLOTS`], whichever is more.
    #[must_use]
    pub fn bytes_bound(ops: u64, clipped: u64, op_flat: u64, op_clipped: u64) -> u64 {
        let slots = |n: u64| n.saturating_mul(2).max(Self::MIN_SLOTS);
        let seg = u64::try_from(std::mem::size_of::<Segment>()).unwrap_or(u64::MAX);
        let op = u64::try_from(std::mem::size_of::<PreparedOp>()).unwrap_or(u64::MAX);
        slots(clipped)
            .saturating_add(slots(op_flat))
            .saturating_add(slots(op_clipped))
            .saturating_mul(seg)
            .saturating_add(slots(ops).saturating_mul(op))
    }

    /// The fewest slots [`Prepared::bytes_bound`] charges a vector: more than
    /// the first allocation of a growing vector (4 for elements this size).
    pub const MIN_SLOTS: u64 = 8;

    /// Draw the rows `rows` of the prepared list onto `surface` (the list's
    /// size) with `raster`. Each op is given only the segments whose rows meet
    /// the band, uncut. Returns the rectangle painted, in block coordinates.
    ///
    /// Drawing every band of a block in order paints exactly what [`draw`]
    /// paints, provided the rasterizer keeps the [`Rasterizer::fill_rows`]
    /// contract.
    ///
    /// # Errors
    ///
    /// [`RasterError::BadInput`] when nothing is prepared, the surface is not
    /// the prepared size, or `rows` is not within the block; any error of the
    /// rasterizer.
    pub fn draw_rows(
        &mut self,
        rows: Range<u32>,
        raster: &mut dyn Rasterizer,
        surface: &mut Surface,
    ) -> Result<PixelRect, RasterError> {
        let size = self.size.ok_or(RasterError::BadInput)?;
        if surface.size() != size || rows.start > rows.end || rows.end > size.height() {
            return Err(RasterError::BadInput);
        }
        let mut damage = PixelRect::default();
        if rows.is_empty() {
            return Ok(damage);
        }
        // The band in raw units; a segment meets it when its rows overlap.
        let one = i64::from(crate::fixed::ONE_RAW);
        let (top, bottom) = (i64::from(rows.start) * one, i64::from(rows.end) * one);
        for op in &self.ops {
            self.band.clear();
            let Some(all) = self.segments.get(op.segments.clone()) else {
                return Err(RasterError::BadInput);
            };
            self.band.extend(all.iter().filter(|s| {
                let (a, b) = (i64::from(s.p0.y.raw()), i64::from(s.p1.y.raw()));
                a.min(b) < bottom && a.max(b) > top
            }));
            if self.band.is_empty() {
                continue;
            }
            let mut sink = PaintSink::new(surface, &op.paint);
            // An override of `fill_rows` that sends rows outside the band
            // still paints only the band.
            let mut band = RowFilter {
                rows: rows.clone(),
                sink: &mut sink,
            };
            raster.fill_rows(size, &self.band, op.rule, rows.clone(), &mut band)?;
            damage = damage.union(sink.damage());
        }
        Ok(damage)
    }
}
