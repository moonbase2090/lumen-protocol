//! A sparse scanline rasterizer with an active edge table.
//!
//! Coverage follows [`crate::raster`]: the fill rule applied to each pixel's
//! winding-weighted area, from signed cell areas. Every segment adds, to each pixel
//! cell it crosses, its vertical extent there (`cover`) and the area it
//! sweeps from the cell's left side (`area`); a sweep from left to right
//! turns the running cover and each cell's area into the pixel's coverage,
//! and the fill rule is applied to that accumulated value.
//!
//! Rows are done one at a time. An active edge table holds only the
//! segments crossing the current row, and rows no segment reaches are
//! skipped. One row of cells is kept, with a bitset of the columns touched,
//! so the sweep visits only those columns and writes the runs between them
//! whole, without sorting. Working memory is one row plus the segments,
//! whatever the block's height or the area covered
//! ([`Rasterizer::scratch_bytes`]).
//!
//! The arithmetic is integer only. Every crossing of a segment with a row
//! or column line is computed from the segment's own two end points and
//! rounded to the nearest 1/256 pixel, so a segment cut at a row lands
//! exactly where the uncut one would.

use crate::fixed::{FRAC_BITS, ONE_RAW};
use crate::geom::{Segment, Size};
use crate::list::FillRule;
use crate::raster::{CoverageSink, RasterError, Rasterizer};

/// Full coverage of one pixel in the units of [`coverage`]: cover counts in
/// 1/256 pixel and is doubled against the area's two summed offsets.
const FULL: i64 = (ONE_RAW as i64) * (ONE_RAW as i64) * 2;

/// A segment oriented downward (`ya < yb`), in raw fixed point.
#[derive(Clone, Copy, Debug)]
struct Line {
    xa: i32,
    ya: i32,
    xb: i32,
    yb: i32,
}

impl Line {
    /// x at `y`, to the nearest 1/256 pixel.
    fn x_at(self, y: i32) -> i32 {
        if y == self.ya {
            return self.xa;
        }
        if y == self.yb {
            return self.xb;
        }
        lerp(self.xa, self.xb, y - self.ya, self.yb - self.ya)
    }

    /// y at `x`, to the nearest 1/256 pixel; the line is not vertical.
    fn y_at(self, x: i32) -> i32 {
        if x == self.xa {
            return self.ya;
        }
        if x == self.xb {
            return self.yb;
        }
        lerp(self.ya, self.yb, x - self.xa, self.xb - self.xa)
    }
}

/// `from + (to - from) * num / den`, rounded to nearest (halves up).
/// Coordinates are within the [`crate::fixed`] range, so the product fits
/// an `i64`; `den != 0` and the result lies between `from` and `to`.
fn lerp(from: i32, to: i32, num: i32, den: i32) -> i32 {
    let (mut scaled, mut denom) = (i64::from(to) - i64::from(from), i64::from(den));
    scaled *= i64::from(num);
    if denom < 0 {
        (scaled, denom) = (-scaled, -denom);
    }
    let step = (2 * scaled + denom).div_euclid(2 * denom);
    i32::try_from(i64::from(from) + step).unwrap_or(from)
}

/// A segment in the edge table.
#[derive(Clone, Copy, Debug)]
struct Active {
    line: Line,
    /// +1 for a segment going down, -1 going up.
    dir: i32,
    /// x where the next row's piece starts, carried from row to row so each
    /// row costs one division.
    x: i32,
}

/// One row's cells. Every entry is zero between rows: the sweep clears what
/// it reads.
#[derive(Debug, Default)]
struct Row {
    cover: Vec<i32>,
    area: Vec<i64>,
    /// One bit per column, set when the column has a cell this row.
    touched: Vec<u64>,
    /// The coverage of the run being collected for the sink.
    out: Vec<u8>,
}

impl Row {
    fn add(&mut self, col: i32, cover: i32, area: i64) {
        let Ok(at) = usize::try_from(col) else {
            return;
        };
        // A cell at `col == width` lies right of every pixel: nothing shows.
        if let (Some(c), Some(a)) = (self.cover.get_mut(at), self.area.get_mut(at)) {
            *c = c.saturating_add(cover);
            *a = a.saturating_add(area);
            if let Some(word) = self.touched.get_mut(at / 64) {
                *word |= 1 << (at % 64);
            }
        }
    }
}

/// The sparse scanline rasterizer. Its buffers are kept between fills and
/// never grow past [`Rasterizer::scratch_bytes`] for the fill at hand.
#[derive(Debug, Default)]
pub struct Sparse {
    edges: Vec<Active>,
    active: Vec<Active>,
    row: Row,
}

impl Sparse {
    /// A rasterizer with no buffers yet.
    #[must_use]
    pub fn new() -> Sparse {
        Sparse::default()
    }

    /// Bytes the buffers hold now.
    #[must_use]
    pub fn held_bytes(&self) -> u64 {
        let bytes = |count: usize, each: usize| (count as u64).saturating_mul(each as u64);
        bytes(self.edges.capacity(), size_of::<Active>())
            .saturating_add(bytes(self.active.capacity(), size_of::<Active>()))
            .saturating_add(bytes(self.row.cover.capacity(), size_of::<i32>()))
            .saturating_add(bytes(self.row.area.capacity(), size_of::<i64>()))
            .saturating_add(bytes(self.row.touched.capacity(), size_of::<u64>()))
            .saturating_add(bytes(self.row.out.capacity(), size_of::<u8>()))
    }

    /// Size the buffers for a fill of `segments` in a block `width` wide,
    /// within [`Rasterizer::scratch_bytes`]. If any buffer was left larger
    /// than this fill needs by an earlier fill, all are given back first:
    /// comparing only the total would keep, say, a wide row next to the
    /// new segment tables, and refuse a fill a fresh rasterizer accepts.
    fn prepare(&mut self, size: Size, segments: usize) -> Result<(), RasterError> {
        let width = usize::try_from(size.width()).map_err(|_| RasterError::OutOfScratch)?;
        let words = width.div_ceil(64);
        let row = &self.row;
        if self.edges.capacity() > segments
            || self.active.capacity() > segments
            || row.cover.capacity() > width
            || row.area.capacity() > width
            || row.touched.capacity() > words
            || row.out.capacity() > width
        {
            *self = Sparse::new();
        }
        let scratch = |_| RasterError::OutOfScratch;
        self.edges.clear();
        self.edges.try_reserve_exact(segments).map_err(scratch)?;
        self.active.clear();
        self.active.try_reserve_exact(segments).map_err(scratch)?;
        let row = &mut self.row;
        row.cover.clear();
        row.cover.try_reserve_exact(width).map_err(scratch)?;
        row.cover.resize(width, 0);
        row.area.clear();
        row.area.try_reserve_exact(width).map_err(scratch)?;
        row.area.resize(width, 0);
        row.touched.clear();
        row.touched.try_reserve_exact(words).map_err(scratch)?;
        row.touched.resize(words, 0);
        row.out.clear();
        row.out.try_reserve_exact(width).map_err(scratch)?;
        if self.held_bytes() > self.scratch_bytes(size, segments as u64) {
            return Err(RasterError::OutOfScratch);
        }
        Ok(())
    }
}

impl Rasterizer for Sparse {
    /// Two edge tables' entries per segment (the sorted list and the active
    /// list), and one row: cover, area, touched bits and the output run.
    fn scratch_bytes(&self, size: Size, segments: u64) -> u64 {
        let width = u64::from(size.width());
        let per_column = (size_of::<i32>() + size_of::<i64>() + size_of::<u8>()) as u64;
        let edges = segments.saturating_mul(2 * size_of::<Active>() as u64);
        let row = width
            .saturating_mul(per_column)
            .saturating_add(width.div_ceil(64).saturating_mul(size_of::<u64>() as u64));
        edges.saturating_add(row)
    }

    fn fill(
        &mut self,
        size: Size,
        segments: &[Segment],
        rule: FillRule,
        sink: &mut dyn CoverageSink,
    ) -> Result<(), RasterError> {
        self.fill_window(size, segments, rule, 0..size.height(), sink)
    }

    /// Only the band's rows are worked: segments ending above it are
    /// skipped, and one reaching into it from above starts where it crosses
    /// the band's top. The output is the whole fill's rows byte for byte
    /// (see [`Sparse::fill_window`]). The scratch is the same as for the
    /// whole block, so `scratch_bytes_rows` keeps its default.
    fn fill_rows(
        &mut self,
        size: Size,
        segments: &[Segment],
        rule: FillRule,
        rows: std::ops::Range<u32>,
        sink: &mut dyn CoverageSink,
    ) -> Result<(), RasterError> {
        self.fill_window(size, segments, rule, rows, sink)
    }
}

impl Sparse {
    /// [`Rasterizer::fill`] for the rows in `rows` only: the same coverage
    /// as the whole fill there, byte for byte, with no work for the rows
    /// before the window. A segment reaching into the window from above
    /// starts at its own x at the window's top, computed from its end
    /// points exactly as the row-by-row fill computes it.
    fn fill_window(
        &mut self,
        size: Size,
        segments: &[Segment],
        rule: FillRule,
        rows: std::ops::Range<u32>,
        sink: &mut dyn CoverageSink,
    ) -> Result<(), RasterError> {
        let right = size.right().raw();
        let bottom = size.bottom().raw();
        let inside = |x: i32, y: i32| (0..=right).contains(&x) && (0..=bottom).contains(&y);
        if segments.iter().any(|s| {
            !inside(s.p0.x.raw(), s.p0.y.raw())
                || !inside(s.p1.x.raw(), s.p1.y.raw())
                || s.p0.y == s.p1.y
        }) {
            return Err(RasterError::BadInput);
        }
        self.prepare(size, segments.len())?;
        for s in segments {
            let (a, b, dir) = if s.p0.y < s.p1.y {
                (s.p0, s.p1, 1)
            } else {
                (s.p1, s.p0, -1)
            };
            let line = Line {
                xa: a.x.raw(),
                ya: a.y.raw(),
                xb: b.x.raw(),
                yb: b.y.raw(),
            };
            self.edges.push(Active {
                line,
                dir,
                x: line.xa,
            });
        }
        self.edges.sort_unstable_by_key(|e| e.line.ya);
        let mut next = 0;
        let mut row = rows.start;
        let end = rows.end.min(size.height());
        while row < end {
            if self.active.is_empty() {
                // Skip rows no segment reaches.
                let Some(e) = self.edges.get(next) else { break };
                row = row.max(u32::try_from(e.line.ya >> FRAC_BITS).unwrap_or(0));
                if row >= end {
                    break;
                }
            }
            let band_top = i32::try_from(row).map_or(bottom, |r| r << FRAC_BITS);
            let band_bottom = band_top + ONE_RAW;
            while let Some(e) = self.edges.get(next) {
                if e.line.ya >= band_bottom {
                    break;
                }
                // A segment ending above this row adds nothing; one that
                // began above it starts where the uncut segment crosses
                // the row's top.
                if e.line.yb > band_top {
                    let mut e = *e;
                    e.x = e.line.x_at(e.line.ya.max(band_top));
                    self.active.push(e);
                }
                next += 1;
            }
            for e in &mut self.active {
                let ya = e.line.ya.max(band_top);
                let yb = e.line.yb.min(band_bottom);
                if ya >= yb {
                    continue;
                }
                let xb = e.line.x_at(yb);
                add_piece(&mut self.row, e.line, (e.x, ya, xb, yb), e.dir);
                e.x = xb;
            }
            self.active.retain(|e| e.line.yb > band_bottom);
            sweep(&mut self.row, row, size.width(), rule, sink);
            row += 1;
        }
        Ok(())
    }
}

/// Add one row's piece of a segment to the cells it crosses.
fn add_piece(cells: &mut Row, line: Line, (xa, ya, xb, yb): (i32, i32, i32, i32), dir: i32) {
    let mut add = |col: i32, fa: i32, fb: i32, dy: i32| {
        if dy != 0 {
            let area = i64::from(dir) * i64::from(fa + fb) * i64::from(dy);
            cells.add(col, dir * dy, area);
        }
    };
    if xa == xb {
        let col = xa >> FRAC_BITS;
        let f = xa - (col << FRAC_BITS);
        add(col, f, f, yb - ya);
        return;
    }
    let (mut x, mut y) = (xa, ya);
    loop {
        let (col, boundary) = if xb > xa {
            let col = x >> FRAC_BITS;
            (col, (col + 1) << FRAC_BITS)
        } else {
            let col = (x - 1) >> FRAC_BITS;
            (col, col << FRAC_BITS)
        };
        let last = if xb > xa {
            xb <= boundary
        } else {
            xb >= boundary
        };
        let (nx, ny) = if last {
            (xb, yb)
        } else {
            (boundary, line.y_at(boundary).clamp(y, yb))
        };
        let base = col << FRAC_BITS;
        add(col, x - base, nx - base, ny - y);
        if last {
            return;
        }
        (x, y) = (nx, ny);
    }
}

/// Coverage 0..=255 of a pixel with running cover `cover` (its own cell
/// included) and `area`, under `rule`: `round(255 a)`, halves up.
fn coverage(cover: i64, area: i64, rule: FillRule) -> u8 {
    let raw = cover
        .saturating_mul(2 * i64::from(ONE_RAW))
        .saturating_sub(area);
    let mut a = raw.saturating_abs();
    match rule {
        FillRule::NonZero => a = a.min(FULL),
        FillRule::EvenOdd => {
            a %= 2 * FULL;
            if a > FULL {
                a = 2 * FULL - a;
            }
        }
    }
    // a is in 0..=FULL, so the result is in 0..=255.
    u8::try_from((a * 255 + FULL / 2) / FULL).unwrap_or(u8::MAX)
}

/// Turn one row's cells into spans, left to right, clearing them.
fn sweep(cells: &mut Row, row: u32, width: u32, rule: FillRule, sink: &mut dyn CoverageSink) {
    let mut run = Run { row, start: 0 };
    let mut cover = 0i64;
    let mut at = 0u32;
    for word in 0..cells.touched.len() {
        let mut bits = std::mem::take(&mut cells.touched[word]);
        while bits != 0 {
            let index = word * 64 + bits.trailing_zeros() as usize;
            bits &= bits - 1;
            let col = u32::try_from(index).unwrap_or(width);
            if col > at {
                run.push(&mut cells.out, sink, at, col - at, coverage(cover, 0, rule));
            }
            let (Some(c), Some(a)) = (cells.cover.get_mut(index), cells.area.get_mut(index)) else {
                continue;
            };
            cover = cover.saturating_add(i64::from(std::mem::take(c)));
            let area = std::mem::take(a);
            run.push(&mut cells.out, sink, col, 1, coverage(cover, area, rule));
            at = col + 1;
        }
    }
    if at < width {
        run.push(
            &mut cells.out,
            sink,
            at,
            width - at,
            coverage(cover, 0, rule),
        );
    }
    run.flush(&mut cells.out, sink);
}

/// Collects consecutive non-zero coverage so the sink gets whole runs.
struct Run {
    row: u32,
    start: u32,
}

impl Run {
    /// `len` pixels from `x` have coverage `alpha`.
    fn push(
        &mut self,
        out: &mut Vec<u8>,
        sink: &mut dyn CoverageSink,
        x: u32,
        len: u32,
        alpha: u8,
    ) {
        if len == 0 {
            return;
        }
        if alpha == 0 {
            self.flush(out, sink);
            return;
        }
        if out.is_empty() {
            self.start = x;
        }
        // Runs are pushed left to right without gaps, and `out` was reserved
        // to the block's width, so this never grows it.
        out.extend(std::iter::repeat_n(alpha, len as usize));
    }

    fn flush(&mut self, out: &mut Vec<u8>, sink: &mut dyn CoverageSink) {
        if !out.is_empty() {
            sink.span(self.row, self.start, out);
            out.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::clip;
    use crate::fixed::Fx;
    use crate::geom::Point;
    use std::collections::BTreeMap;

    /// Every non-zero pixel, from the spans.
    #[derive(Default)]
    struct Pixels(BTreeMap<(u32, u32), u8>);

    impl CoverageSink for Pixels {
        fn span(&mut self, y: u32, x: u32, coverage: &[u8]) {
            for (k, &c) in coverage.iter().enumerate() {
                if c != 0 {
                    self.0.insert((x + u32::try_from(k).unwrap_or(0), y), c);
                }
            }
        }
    }

    /// A small deterministic generator, so the cases are bounded.
    struct Lcg(u64);

    impl Lcg {
        fn below(&mut self, n: u32) -> u32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            u32::try_from((self.0 >> 33) % u64::from(n.max(1))).unwrap_or(0)
        }

        /// A raw fixed-point coordinate from `lo` to `hi` pixels.
        fn coord(&mut self, lo: i32, hi: i32) -> Fx {
            let span = u32::try_from((hi - lo) * ONE_RAW).unwrap_or(1);
            Fx::from_raw(lo * ONE_RAW + i32::try_from(self.below(span)).unwrap_or(0))
        }
    }

    #[test]
    fn a_window_of_rows_is_the_whole_fill_there_byte_for_byte() -> Result<(), RasterError> {
        let size = Size::new(24, 40).map_err(|_| RasterError::BadInput)?;
        let mut rng = Lcg(23);
        let mut sparse = Sparse::new();
        for _ in 0..200 {
            // Outlines reaching past the block, so segments start above and
            // end below most windows, as they do in a band.
            let n = 3 + rng.below(10);
            let points: Vec<Point> = (0..n)
                .map(|_| Point::new(rng.coord(-8, 32), rng.coord(-8, 48)))
                .collect();
            let outline: Vec<Segment> = (0..points.len())
                .map(|i| Segment::new(points[i], points[(i + 1) % points.len()]))
                .collect();
            let mut segments = Vec::new();
            clip(size, &outline, &mut segments);
            let rule = if rng.below(2) == 0 {
                FillRule::NonZero
            } else {
                FillRule::EvenOdd
            };
            let mut whole = Pixels::default();
            sparse.fill(size, &segments, rule, &mut whole)?;
            let start = rng.below(size.height());
            let end = start + 1 + rng.below(size.height() - start + 4);
            let mut window = Pixels::default();
            sparse.fill_window(size, &segments, rule, start..end, &mut window)?;
            let want: BTreeMap<_, _> = whole
                .0
                .into_iter()
                .filter(|((_, y), _)| (start..end).contains(y))
                .collect();
            assert_eq!(window.0, want, "rows {start}..{end}, {rule:?}, {points:?}");
        }
        Ok(())
    }
}
