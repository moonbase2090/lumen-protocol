//! How many of a list's segments can meet one band of rows.
//!
//! Drawing a band hands the rasterizer only the segments whose rows overlap it
//! (see [`crate::draw::Prepared::draw_rows`]), so the work of a band is mostly
//! that of the segments that reach it, not of every segment in the list. A long
//! polyline has thousands of segments, and a band of a few rows sees a small
//! share of them.
//!
//! Admission does not flatten anything, so the share is bounded from the path
//! elements: every segment an element gives lies in the rows of its control
//! points (grown by what a stroke reaches), and the count of segments an
//! element gives is the bound admission already charges for it. [`table`]
//! sums those counts over every element that can meet a window of rows, for
//! windows of 1, 2, 4, ... rows, and keeps the largest sum of each size.

use crate::Fx;
use crate::admission::stroke_margin;
use crate::fixed::FRAC_BITS;
use crate::flatten::{cubic_segments, quad_segments};
use crate::geom::{Point, Size};
use crate::list::{DisplayList, Op, PathEl};
use crate::stroke::{cap_cost, join_cost};

/// Window sizes in the table: `1 << k` rows for `k` in `0..LEN`. The block's
/// side is at most 16,384 rows, which is `1 << 14`.
pub const LEN: usize = 15;

/// The rows `lo..=hi` (raw 24.8, so any `i64`) of a block of `height` rows,
/// clipped to it, or `None` when none of them is inside.
fn rows(lo: i64, hi: i64, height: usize) -> Option<(usize, usize)> {
    let (lo, hi) = (lo >> FRAC_BITS, hi >> FRAC_BITS);
    if hi < 0 || lo >= i64::try_from(height).ok()? {
        return None;
    }
    let top = usize::try_from(lo.max(0)).ok()?;
    let bottom = usize::try_from(hi).ok()?.min(height - 1);
    Some((top, bottom))
}

/// Segment counts by the first and last row of what they can touch.
struct Spans {
    starts: Vec<u64>,
    ends: Vec<u64>,
    /// Every count added, inside the block or not.
    counted: u128,
}

impl Spans {
    fn add(&mut self, lo: i64, hi: i64, count: u64) {
        self.counted += u128::from(count);
        if let Some((top, bottom)) = rows(lo, hi, self.starts.len()) {
            self.starts[top] = self.starts[top].saturating_add(count);
            self.ends[bottom] = self.ends[bottom].saturating_add(count);
        }
    }
}

/// The rows of the points seen so far in a subpath, and the counts that belong
/// to the whole subpath: its closing edges and its caps.
#[derive(Clone, Copy)]
struct Sub {
    lo: i64,
    hi: i64,
    whole: u64,
}

impl Sub {
    fn include(sub: &mut Option<Sub>, ys: &[Fx]) {
        for y in ys {
            let y = i64::from(y.raw());
            match sub {
                Some(s) => {
                    s.lo = s.lo.min(y);
                    s.hi = s.hi.max(y);
                }
                None => {
                    *sub = Some(Sub {
                        lo: y,
                        hi: y,
                        whole: 0,
                    });
                }
            }
        }
    }
}

/// The most segments of `list` that can meet any `1 << k` consecutive rows,
/// for `k` in `0..LEN`, never more than `total` (the list's segment bound).
///
/// Every count of the list's bound goes somewhere: what the elements do not
/// account for is added to every window, so the table is an upper bound however
/// the list is cut.
#[must_use]
pub fn table(list: &DisplayList, tol: Fx, total: u64) -> [u64; LEN] {
    let height = usize::try_from(list.size().height()).unwrap_or(0);
    let mut spans = Spans {
        starts: vec![0; height],
        ends: vec![0; height],
        counted: 0,
    };
    for op in list.ops() {
        add_op(op, tol, &mut spans);
    }
    let slack = u64::try_from(u128::from(total).saturating_sub(spans.counted)).unwrap_or(u64::MAX);
    windows(&spans, slack, total, list.size())
}

fn add_op(op: &Op, tol: Fx, spans: &mut Spans) {
    // A stroke gives each piece a rectangle and a join, and each subpath two
    // caps; a fill gives each piece one segment.
    let (margin, per_piece, caps) = match op {
        Op::Fill { .. } => (0, 1, 0),
        Op::Stroke { style, .. } => (
            stroke_margin(style),
            4 + join_cost(style, tol),
            2 * cap_cost(style, tol),
        ),
    };
    let mut sub: Option<Sub> = None;
    let mut cur: Option<Point> = None;
    let mut start: Option<Point> = None;
    let flush = |sub: &mut Option<Sub>, spans: &mut Spans| {
        if let Some(s) = sub.take() {
            spans.add(
                s.lo.saturating_sub(margin),
                s.hi.saturating_add(margin),
                s.whole,
            );
        }
    };
    let element =
        |sub: &mut Option<Sub>, spans: &mut Spans, from: Option<Point>, ys: &[Fx], pieces: u64| {
            Sub::include(sub, ys);
            let (mut lo, mut hi) = (i64::MAX, i64::MIN);
            for y in from.map(|p| p.y).iter().chain(ys) {
                let y = i64::from(y.raw());
                lo = lo.min(y);
                hi = hi.max(y);
            }
            if let Some(s) = sub {
                s.lo = s.lo.min(lo);
                s.hi = s.hi.max(hi);
            }
            spans.add(
                lo.saturating_sub(margin),
                hi.saturating_add(margin),
                pieces.saturating_mul(per_piece),
            );
        };
    for el in op.path().elements() {
        match *el {
            PathEl::MoveTo(p) => {
                flush(&mut sub, spans);
                Sub::include(&mut sub, &[p.y]);
                // The closing edge of the subpath this starts, and its caps.
                if let Some(s) = &mut sub {
                    s.whole = per_piece.saturating_add(caps);
                }
                cur = Some(p);
                start = Some(p);
            }
            PathEl::LineTo(p) => {
                element(&mut sub, spans, cur, &[p.y], 1);
                cur = Some(p);
            }
            PathEl::QuadTo(c, p) => {
                let n = cur.map_or(0, |p0| quad_segments(p0, c, p, tol));
                element(&mut sub, spans, cur, &[c.y, p.y], u64::from(n));
                cur = Some(p);
            }
            PathEl::CubicTo(c1, c2, p) => {
                let n = cur.map_or(0, |p0| cubic_segments(p0, c1, c2, p, tol));
                element(&mut sub, spans, cur, &[c1.y, c2.y, p.y], u64::from(n));
                cur = Some(p);
            }
            PathEl::Close => {
                // Its own closing edge and the one of the subpath it starts
                // at the same point, and two more caps.
                if let Some(s) = &mut sub {
                    s.whole = s
                        .whole
                        .saturating_add(per_piece.saturating_mul(2))
                        .saturating_add(caps);
                }
                if cur.is_some() {
                    cur = start;
                }
            }
        }
    }
    flush(&mut sub, spans);
}

/// The largest sum over windows of each size, from prefix sums of `spans`.
fn windows(spans: &Spans, slack: u64, total: u64, size: Size) -> [u64; LEN] {
    let height = spans.starts.len();
    // started[y]: counts whose first row is at most y. ended[y]: counts whose
    // last row is before y. A window y..y+r meets what started by its last row
    // and has not ended before its first.
    let mut started = Vec::with_capacity(height);
    let mut ended = Vec::with_capacity(height + 1);
    let (mut s, mut e) = (0_u64, 0_u64);
    ended.push(0);
    for (&starts, &ends) in spans.starts.iter().zip(&spans.ends) {
        s = s.saturating_add(starts);
        e = e.saturating_add(ends);
        started.push(s);
        ended.push(e);
    }
    let mut out = [total; LEN];
    if height == 0 || size.height() == 0 {
        return out;
    }
    for (k, slot) in out.iter_mut().enumerate() {
        let r = 1_usize << k;
        let mut best = 0_u64;
        for (y, before) in ended.iter().take(height).enumerate() {
            let last = (y + r - 1).min(height - 1);
            best = best.max(started[last].saturating_sub(*before));
        }
        *slot = best.saturating_add(slack).min(total);
    }
    out
}
