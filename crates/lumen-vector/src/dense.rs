//! The dense accumulation-buffer rasterizer.
//!
//! Every edge adds the signed area it covers to a buffer of one `i64` per
//! pixel, and a running sum along each row then gives the winding-weighted
//! area of every pixel, with no sampling. The fill rule is applied to that
//! sum: clamped to one for non-zero, folded every second winding for even-odd
//! (see [`crate::raster`] for how that meets the coverage definition).
//!
//! The buffer is the size of the block, or of the band of rows being filled,
//! made once and reused for every fill of that shape. Beside it, each row keeps a mask of the tiles of columns an
//! edge added to: a tile no edge touched is skipped while the running sum is
//! zero and sent at one coverage while it is not, so a fill costs its edges
//! plus the pixels it covers, not the whole block.
//!
//! Units: input coordinates are in 1/256 pixel, and the rasterizer works in
//! 1/65536 pixel, so the x where an edge crosses a row boundary, and each
//! column's share of an edge's height, are kept to 1/65536 pixel rather than
//! rounded to the input's 1/256. One edge adds at most 2^16 x 2^16 = 2^32 to
//! a pixel row, and a fully covered pixel sums to 2^32 per winding. Sums are
//! 64-bit, so they stay exact, winding count and parity alike, until 2^31
//! edges overlap: more segments than fit in memory. They saturate beyond that
//! rather than wrap.

use crate::fixed::FRAC_BITS;
use crate::geom::{Segment, Size};
use crate::list::FillRule;
use crate::raster::{CoverageSink, RasterError, Rasterizer};
use std::ops::Range;

/// Fraction bits the rasterizer works in: 8 more than the input's.
const SUB: u32 = 16;
/// Bits an input coordinate is shifted by to reach [`SUB`].
const EXTRA: u32 = SUB - FRAC_BITS;
/// One pixel in the rasterizer's units.
const ONE: i64 = 1 << SUB;
/// Coverage of one fully covered pixel, in the buffer's units.
const FULL: u64 = 1 << (2 * SUB);
/// Columns of the buffer beyond the block: an edge on the right side of the
/// block adds into the column after the last.
const SLACK: u64 = 2;
/// Tiles a row is split into for skipping: one bit each in a `u64`.
const TILES: usize = 64;

/// The dense rasterizer. It holds its buffers between fills and remakes them
/// only when the width or the number of rows filled changes.
#[derive(Debug, Clone, Default)]
pub struct Dense {
    /// Width and rows the buffers are made for.
    shape: Option<(u32, u32)>,
    /// The block row that buffer row 0 holds.
    origin: u32,
    stride: usize,
    tile_shift: u32,
    acc: Vec<i64>,
    tiles: Vec<u64>,
    coverage: Vec<u8>,
    rows: (usize, usize),
}

impl Dense {
    /// A rasterizer with no buffers yet; the first fill makes them.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The bytes the buffers take for a block of `size`: the 8-byte
    /// accumulation cells, a tile mask per row and one row of coverage.
    #[must_use]
    pub fn bytes(size: Size) -> u64 {
        Dense::bytes_for(size.width(), size.height())
    }

    /// The bytes the buffers take for `rows` rows of a block `width` wide.
    fn bytes_for(width: u32, rows: u32) -> u64 {
        let (w, h) = (u64::from(width), u64::from(rows));
        // Sides are at most 2^14, so none of this comes near overflow; it
        // saturates all the same.
        (w + SLACK)
            .saturating_mul(h)
            .saturating_mul(8)
            .saturating_add(h.saturating_mul(8))
            .saturating_add(w)
    }

    /// Have buffers for `rows` rows of a block `width` wide, all zero.
    fn ensure(&mut self, width: u32, rows: u32) -> Result<(), RasterError> {
        if self.shape == Some((width, rows)) {
            return Ok(());
        }
        self.shape = None;
        let w = usize::try_from(width).map_err(|_| RasterError::OutOfScratch)?;
        let h = usize::try_from(rows).map_err(|_| RasterError::OutOfScratch)?;
        let stride = w + 2;
        let cells = stride.checked_mul(h).ok_or(RasterError::OutOfScratch)?;
        self.acc = zeroed(cells)?;
        self.tiles = zeroed(h)?;
        self.coverage = zeroed(w)?;
        self.stride = stride;
        self.tile_shift = 0;
        while (TILES << self.tile_shift) < stride {
            self.tile_shift += 1;
        }
        self.rows = (usize::MAX, 0);
        self.shape = Some((width, rows));
        Ok(())
    }

    /// Add the part of an edge that lies inside the band of rows the buffer
    /// holds. The edge lies inside the block. Where the band cuts it, x is
    /// worked out from its own ends exactly as a fill of the whole block works
    /// it out at that row, so a band matches the whole block byte for byte.
    fn add_segment(&mut self, s: Segment, band: (i64, i64)) {
        let a = (
            i64::from(s.p0.x.raw()) << EXTRA,
            i64::from(s.p0.y.raw()) << EXTRA,
        );
        let b = (
            i64::from(s.p1.x.raw()) << EXTRA,
            i64::from(s.p1.y.raw()) << EXTRA,
        );
        let (dir, top, bot) = match a.1.cmp(&b.1) {
            std::cmp::Ordering::Equal => return,
            std::cmp::Ordering::Less => (1, a, b),
            std::cmp::Ordering::Greater => (-1, b, a),
        };
        let (dx, dy) = (bot.0 - top.0, bot.1 - top.1);
        let x_at = |y: i64| top.0 + lerp(y - top.1, dx, dy);
        let (start, end) = (top.1.max(band.0), bot.1.min(band.1));
        if start >= end {
            return;
        }
        let origin = i64::from(self.origin);
        let (Ok(first), Ok(last)) = (
            usize::try_from((start >> SUB) - origin),
            usize::try_from(((end - 1) >> SUB) - origin),
        ) else {
            return;
        };
        self.rows = (self.rows.0.min(first), self.rows.1.max(last + 1));
        let mut y = start;
        let mut x = if start == top.1 { top.0 } else { x_at(start) };
        while y < end {
            let row = y >> SUB;
            let next = ((row + 1) * ONE).min(end);
            let x_next = if next == bot.1 { bot.0 } else { x_at(next) };
            let Ok(row) = usize::try_from(row - origin) else {
                return;
            };
            self.add_row(row, x, x_next, dir * (next - y));
            y = next;
            x = x_next;
        }
    }

    /// Add the piece of an edge inside one pixel row, from `xa` to `xb`,
    /// covering `dy` of the row's height (negative for an upward edge).
    fn add_row(&mut self, row: usize, xa: i64, xb: i64, dy: i64) {
        let (xl, xr) = if xa <= xb { (xa, xb) } else { (xb, xa) };
        let base = row * self.stride;
        if xl == xr {
            let col = xl >> SUB;
            self.add_cell(row, base, col, dy, xl - col * ONE);
            return;
        }
        let first = xl >> SUB;
        let last = (xr - 1) >> SUB;
        let width = xr - xl;
        // Split the magnitude, so that rounding is the same for an upward and
        // a downward edge, and apply the sign to each part.
        let (sign, mag) = (dy.signum(), dy.abs());
        let mut done = 0;
        for col in first..=last {
            let lo = xl.max(col * ONE);
            let hi = xr.min((col + 1) * ONE);
            // The part this column takes, by its share of the run, as a
            // difference of running totals so that the parts sum to dy exactly.
            let upto = lerp(hi - xl, mag, width);
            self.add_cell(
                row,
                base,
                col,
                sign * (upto - done),
                i64::midpoint(lo, hi) - col * ONE,
            );
            done = upto;
        }
    }

    /// Add `dy` of edge at `frac` (0 to [`ONE`]) across column `col`: the part of
    /// the pixel right of the edge, and the rest of the row after it.
    fn add_cell(&mut self, row: usize, base: usize, col: i64, dy: i64, frac: i64) {
        let Ok(col) = usize::try_from(col) else {
            return;
        };
        let here = dy.saturating_mul(ONE - frac);
        let after = dy.saturating_mul(frac);
        let i = base + col;
        if let Some(cell) = self.acc.get_mut(i) {
            *cell = cell.saturating_add(here);
        }
        if let Some(cell) = self.acc.get_mut(i + 1) {
            *cell = cell.saturating_add(after);
        }
        if let Some(mask) = self.tiles.get_mut(row) {
            *mask |= (1 << (col >> self.tile_shift)) | (1 << ((col + 1) >> self.tile_shift));
        }
    }

    /// Turn the touched rows into coverage, send it to `sink`, and clear the
    /// buffer behind.
    fn resolve(&mut self, rule: FillRule, sink: &mut dyn CoverageSink) {
        let (row0, row1) = std::mem::replace(&mut self.rows, (usize::MAX, 0));
        let w = self.coverage.len();
        let tile = 1_usize << self.tile_shift;
        for row in row0..row1.min(self.tiles.len()) {
            let Some(mask) = self.tiles.get_mut(row).map(std::mem::take) else {
                continue;
            };
            if mask == 0 {
                continue;
            }
            let base = row * self.stride;
            let Some(cells) = self.acc.get_mut(base..base + self.stride) else {
                continue;
            };
            let mut sum = 0_i64;
            // Runs of columns with coverage written, sent once the row is done.
            let mut spans = [(0_usize, 0_usize); TILES];
            let mut n = 0;
            let mut run: Option<usize> = None;
            let mut reach = 0;
            for t in 0..TILES {
                let c0 = t * tile;
                if c0 >= self.stride || (mask >> t == 0 && sum == 0) {
                    break;
                }
                let c1 = (c0 + tile).min(self.stride);
                if mask & (1 << t) == 0 {
                    if sum == 0 {
                        if let Some(s) = run.take() {
                            push_span(&mut spans, &mut n, s, reach);
                        }
                        continue;
                    }
                    let a = alpha(sum, rule);
                    if let Some(out) = self.coverage.get_mut(c0.min(w)..c1.min(w)) {
                        out.fill(a);
                    }
                } else {
                    let out = self
                        .coverage
                        .get_mut(c0.min(w)..c1.min(w))
                        .unwrap_or(&mut []);
                    let mut outs = out.iter_mut();
                    for cell in cells.get_mut(c0..c1).unwrap_or(&mut []) {
                        sum = sum.saturating_add(*cell);
                        *cell = 0;
                        if let Some(o) = outs.next() {
                            *o = alpha(sum, rule);
                        }
                    }
                }
                run.get_or_insert(c0.min(w));
                reach = c1.min(w);
            }
            if let Some(s) = run {
                push_span(&mut spans, &mut n, s, reach);
            }
            let Some(y) = u32::try_from(row)
                .ok()
                .and_then(|r| r.checked_add(self.origin))
            else {
                continue;
            };
            for &(s, e) in spans.get(..n).unwrap_or(&[]) {
                let Some(cov) = self.coverage.get(s..e) else {
                    continue;
                };
                // Leave out the pixels at either end with no coverage.
                let Some(lead) = cov.iter().position(|&a| a != 0) else {
                    continue;
                };
                let trail = cov.iter().rposition(|&a| a != 0).unwrap_or(lead);
                if let (Some(cov), Ok(x)) = (cov.get(lead..=trail), u32::try_from(s + lead)) {
                    sink.span(y, x, cov);
                }
            }
        }
    }
}

impl Rasterizer for Dense {
    /// The buffers for the block: they do not grow with the segment count.
    fn scratch_bytes(&self, size: Size, _segments: u64) -> u64 {
        Dense::bytes(size)
    }

    fn fill(
        &mut self,
        size: Size,
        segments: &[Segment],
        rule: FillRule,
        sink: &mut dyn CoverageSink,
    ) -> Result<(), RasterError> {
        self.fill_rows(size, segments, rule, 0..size.height(), sink)
    }

    /// The buffers for the band alone: `rows` rows of the block's width,
    /// whatever the segment count.
    fn scratch_bytes_rows(&self, size: Size, _segments: u64, rows: Range<u32>) -> u64 {
        let (start, end) = band(size, &rows);
        Dense::bytes_for(size.width(), end - start)
    }

    fn fill_rows(
        &mut self,
        size: Size,
        segments: &[Segment],
        rule: FillRule,
        rows: Range<u32>,
        sink: &mut dyn CoverageSink,
    ) -> Result<(), RasterError> {
        let (right, bottom) = (size.right().raw(), size.bottom().raw());
        let inside = |v: i32, max: i32| (0..=max).contains(&v);
        // Check the whole input first, so that a refused fill leaves the
        // buffer untouched.
        if !segments.iter().all(|s| {
            s.p0.y != s.p1.y
                && inside(s.p0.x.raw(), right)
                && inside(s.p1.x.raw(), right)
                && inside(s.p0.y.raw(), bottom)
                && inside(s.p1.y.raw(), bottom)
        }) {
            return Err(RasterError::BadInput);
        }
        let (start, end) = band(size, &rows);
        if start == end {
            return Ok(());
        }
        self.ensure(size.width(), end - start)?;
        self.origin = start;
        let window = (i64::from(start) << SUB, i64::from(end) << SUB);
        for &s in segments {
            self.add_segment(s, window);
        }
        self.resolve(rule, sink);
        Ok(())
    }
}

/// The rows of `rows` that lie in a block of `size`, as `start..end`.
fn band(size: Size, rows: &Range<u32>) -> (u32, u32) {
    let end = rows.end.min(size.height());
    (rows.start.min(end), end)
}

/// Record the run of columns `s..e`, if it has any.
fn push_span(spans: &mut [(usize, usize); TILES], n: &mut usize, s: usize, e: usize) {
    if s < e
        && let Some(slot) = spans.get_mut(*n)
    {
        *slot = (s, e);
        *n += 1;
    }
}

/// The 8-bit coverage of a pixel whose winding-weighted area is `sum`:
/// `round(255 a)`, halves up.
#[inline]
fn alpha(sum: i64, rule: FillRule) -> u8 {
    let m = sum.unsigned_abs();
    let cov = match rule {
        FillRule::NonZero => m.min(FULL),
        FillRule::EvenOdd => {
            // FULL is a power of two, so the remainder is a mask.
            let m = m & (2 * FULL - 1);
            if m > FULL { 2 * FULL - m } else { m }
        }
    };
    u8::try_from((cov * 255 + FULL / 2) >> (2 * SUB)).unwrap_or(u8::MAX)
}

/// `n * num / den`, rounded toward negative infinity. In-bounds coordinates
/// keep the product well inside 64 bits; 128 bits are used if it is not. A
/// zero `den` gives zero.
fn lerp(n: i64, num: i64, den: i64) -> i64 {
    if den == 0 {
        return 0;
    }
    if let Some(p) = n.checked_mul(num) {
        return p.div_euclid(den);
    }
    let v = (i128::from(n) * i128::from(num)).div_euclid(i128::from(den));
    i64::try_from(v).unwrap_or(if v < 0 { i64::MIN } else { i64::MAX })
}

/// `len` zeros, or [`RasterError::OutOfScratch`] instead of an abort when the
/// allocation fails.
fn zeroed<T: Copy + Default>(len: usize) -> Result<Vec<T>, RasterError> {
    let mut v = Vec::new();
    v.try_reserve_exact(len)
        .map_err(|_| RasterError::OutOfScratch)?;
    v.resize(len, T::default());
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn even_odd_folds_every_second_winding_back() {
        let full = i64::try_from(FULL).unwrap_or(0);
        assert_eq!(alpha(full, FillRule::EvenOdd), 255);
        assert_eq!(alpha(2 * full, FillRule::EvenOdd), 0);
        assert_eq!(alpha(-3 * full, FillRule::EvenOdd), 255);
        assert_eq!(alpha(full / 2, FillRule::EvenOdd), 128);
        assert_eq!(alpha(2 * full + full / 2, FillRule::EvenOdd), 128);
        assert_eq!(alpha(2 * full, FillRule::NonZero), 255);
        assert_eq!(alpha(-full / 2, FillRule::NonZero), 128);
        // Past where a 32-bit sum would saturate, parity and count still hold.
        assert_eq!(alpha(32_769 * full, FillRule::EvenOdd), 255);
        assert_eq!(alpha(-32_770 * full, FillRule::EvenOdd), 0);
        assert_eq!(alpha(1 << 40, FillRule::NonZero), 255);
    }

    #[test]
    fn lerp_floors_and_survives_extreme_products() {
        assert_eq!(lerp(1, -1, 2), -1);
        assert_eq!(lerp(3, 5, 2), 7);
        assert_eq!(lerp(i64::MAX, i64::MAX, 1), i64::MAX);
        assert_eq!(lerp(5, 5, 0), 0);
    }
}
