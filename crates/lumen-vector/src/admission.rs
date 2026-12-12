//! Admission: cost a display list before anything is drawn, and refuse it
//! whole when it is over budget.
//!
//! One pass over the list works out, without flattening a curve or touching a
//! pixel:
//!
//! - the **segments** the drawing can give, from [`flatten::fill_segment_bound`]
//!   (the same count the flattener cuts to, so the bound is exact by
//!   construction) and, for a stroke, [`stroke_segment_bound`];
//! - the **rows** each op can touch, from the bounds of its control points
//!   clipped to the block (a stroke's bounds grown by what its width, joins
//!   and caps can reach);
//! - the **work** that makes: for each op its segments to clip, its segments
//!   times its rows to scan, and the pixels it can paint, a gradient costing
//!   more per pixel than a solid colour;
//! - the **memory** the draw can hold: the surface, the flattened segments of
//!   the largest op, and the rasterizer's own scratch.
//!
//! Every sum and product is a checked `u128`. An overflow is a refusal, never
//! a wrap and never a saturated number that looks small. Nothing here uses a
//! float.
//!
//! [`Charged`] then pays the memory to the document's budget ledger and gives
//! it back when it is dropped.

use crate::Fx;
use crate::clip::MAX_PIECES;
use crate::flatten::fill_segment_bound;
use crate::geom::Point;
use crate::geom::{Segment, Size};
use crate::list::{Cap, DisplayList, Join, Op, Paint, Path, StrokeStyle};
use crate::paint::Surface;
use crate::raster::Rasterizer;
use crate::reach;
use crate::stroke::stroke_segment_bound;
use lumen_budget::{Claimant, Denied, Ledger, ReleaseError, Resource, Ticket};
use std::sync::{Arc, Mutex, PoisonError};

/// The most one op may cost, the whole list may cost, and the memory it may
/// hold. These are proposals until the clean-VM timings set them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Most ops in a list.
    pub max_ops: u64,
    /// Most path elements in a list, all ops together.
    pub max_elements: u64,
    /// Most segments in one op after flattening (and stroking).
    pub max_op_segments: u64,
    /// Most segments in a list, all ops together.
    pub max_segments: u64,
    /// The most estimated work, in nanoseconds of the reference core
    /// ([`Admitted::work`]), a list may have and still be drawn on the render
    /// path in one frame. A list over this and within `max_work` is admitted to
    /// be drawn off the render thread, in tiles.
    pub inline_work: u64,
    /// The most estimated work a list may have at all, in nanoseconds of the
    /// reference core: the total ceiling for a list drawn off the render thread.
    /// A list over it is refused whole before anything is drawn.
    pub max_work: u64,
    /// The most estimated work one producer may have admitted in any second, in
    /// nanoseconds of the reference core, so that resubmitting a drawing cannot
    /// pin a core. See [`WorkMeter`].
    pub producer_work_per_sec: u64,
    /// Most bytes a draw may hold: surface, flattened segments and scratch.
    pub max_bytes: u64,
    /// The flattening tolerance the draw will use.
    pub tolerance: Fx,
}

impl Limits {
    /// The names [`Limits::advertised`] gives, in its order. They are also the
    /// keys of the terminal setting that raises a limit, so they are stable.
    pub const NAMES: [&'static str; 9] = [
        "max_ops",
        "max_elements",
        "max_op_segments",
        "max_segments",
        "inline_work",
        "max_work",
        "producer_work_per_sec",
        "max_bytes",
        "tolerance_raw",
    ];

    /// The limits that apply: the `defaults`, raised by the terminal's own
    /// setting `local` and lowered by `policy`, each of which may be absent.
    ///
    /// For a count or a budget, per field, `min(policy, max(default, local))`:
    /// the local setting can only raise a limit above its default, and policy
    /// always has the last word. For the tolerance, which works the other way (a
    /// smaller one is more work), `max(policy, min(default, local))`, and never
    /// below [`crate::flatten::MIN_TOLERANCE`].
    ///
    /// A local setting can raise a limit up to the arithmetic ceiling, which is
    /// `u64::MAX`: the cost sums are checked 128-bit, so no value of a limit can
    /// make them wrap, and an absurd one only admits what the machine then cannot
    /// draw.
    #[must_use]
    pub fn resolve(defaults: Limits, local: Option<&Limits>, policy: Option<&Limits>) -> Limits {
        fn count(default: u64, local: Option<u64>, policy: Option<u64>) -> u64 {
            let raised = local.map_or(default, |l| default.max(l));
            policy.map_or(raised, |p| raised.min(p))
        }
        let raw = |t: Fx| i64::from(t.raw());
        let tolerance = {
            let lowered = local.map_or(raw(defaults.tolerance), |l| {
                raw(defaults.tolerance).min(raw(l.tolerance))
            });
            let coarsest = policy.map_or(lowered, |p| lowered.max(raw(p.tolerance)));
            let floor = raw(crate::flatten::MIN_TOLERANCE);
            Fx::from_raw_i64(coarsest.max(floor))
        };
        Limits {
            max_ops: count(
                defaults.max_ops,
                local.map(|l| l.max_ops),
                policy.map(|p| p.max_ops),
            ),
            max_elements: count(
                defaults.max_elements,
                local.map(|l| l.max_elements),
                policy.map(|p| p.max_elements),
            ),
            max_op_segments: count(
                defaults.max_op_segments,
                local.map(|l| l.max_op_segments),
                policy.map(|p| p.max_op_segments),
            ),
            max_segments: count(
                defaults.max_segments,
                local.map(|l| l.max_segments),
                policy.map(|p| p.max_segments),
            ),
            inline_work: count(
                defaults.inline_work,
                local.map(|l| l.inline_work),
                policy.map(|p| p.inline_work),
            ),
            max_work: count(
                defaults.max_work,
                local.map(|l| l.max_work),
                policy.map(|p| p.max_work),
            ),
            producer_work_per_sec: count(
                defaults.producer_work_per_sec,
                local.map(|l| l.producer_work_per_sec),
                policy.map(|p| p.producer_work_per_sec),
            ),
            max_bytes: count(
                defaults.max_bytes,
                local.map(|l| l.max_bytes),
                policy.map(|p| p.max_bytes),
            ),
            tolerance,
        }
    }

    /// Every limit as a name and a value, in the order of [`Limits::NAMES`], for
    /// the capability query so a producer can fit its drawing to them. The
    /// tolerance is its raw 24.8 value.
    #[must_use]
    pub fn advertised(&self) -> Vec<(&'static str, u64)> {
        let values = [
            self.max_ops,
            self.max_elements,
            self.max_op_segments,
            self.max_segments,
            self.inline_work,
            self.max_work,
            self.producer_work_per_sec,
            self.max_bytes,
            u64::try_from(self.tolerance.raw()).unwrap_or(0),
        ];
        Limits::NAMES.into_iter().zip(values).collect()
    }

    /// The proposed limits.
    #[must_use]
    pub const fn proposed() -> Limits {
        Limits {
            max_ops: 4_096,
            max_elements: 1_048_576,
            max_op_segments: 4_194_304,
            max_segments: 8_388_608,
            inline_work: 16_000_000,
            max_work: 250_000_000,
            producer_work_per_sec: 500_000_000,
            max_bytes: 256 * 1024 * 1024,
            tolerance: crate::flatten::DEFAULT_TOLERANCE,
        }
    }
}

/// Why a list was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// More ops than [`Limits::max_ops`].
    TooManyOps,
    /// More path elements than [`Limits::max_elements`].
    TooManyElements,
    /// An op over [`Limits::max_op_segments`].
    OpTooComplex,
    /// The list over [`Limits::max_segments`].
    TooManySegments,
    /// The work over [`Limits::max_work`].
    OverWork,
    /// The memory over [`Limits::max_bytes`].
    OverMemory,
    /// The producer has had its share of work admitted this second. See
    /// [`WorkMeter`].
    ProducerBusy,
    /// A figure did not fit in 128 bits. The list is far over any limit.
    Overflow,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refused::TooManyOps => "the drawing has too many operations",
            Refused::TooManyElements => "the drawing has too many path elements",
            Refused::OpTooComplex => "one operation has too many segments",
            Refused::TooManySegments => "the drawing has too many segments",
            Refused::OverWork => "the drawing is too much work to draw",
            Refused::OverMemory => "the drawing needs too much memory",
            Refused::ProducerBusy => "the producer has used its work for this second",
            Refused::Overflow => "the drawing's cost does not fit in 128 bits",
        })
    }
}

impl std::error::Error for Refused {}

/// Where an admitted list is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Its work fits one frame ([`Limits::inline_work`]): drawn on the render
    /// path.
    Inline,
    /// Over one frame, within [`Limits::max_work`]: drawn off the render thread,
    /// in tiles, and shown when it is done.
    Tiled,
}

/// What a unit of each kind of work costs, in hundredths of a nanosecond of the
/// reference core. The estimate of the time a draw takes is the sum of these
/// times the counts of [`Admitted`].
///
/// These are an estimate of cost, not a limit: a limit is a [`Limits`] field.
/// Fitted to the reference workload corpus on a clean Linux arm64 virtual machine
/// (6 cores), by least squares on the relative error of the 95th-percentile draw
/// time of the slower of the dense and sparse rasterizers, then scaled so that
/// every corpus list is estimated at no less than it took, and then by a further
/// tenth, so that the worst run of the widest block (which sat 7% above its
/// 95th percentile) is covered too. The estimate errs towards refusing and
/// tiling, never towards admitting a list that takes longer than the estimate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Calibration {
    /// Per op: setting up a fill, its paint and its sink.
    pub op: u64,
    /// Per segment: flatten or stroke, clip, and sort or accumulate.
    pub segment: u64,
    /// Per row a segment spans: the scan.
    pub scan_row: u64,
    /// Per painted pixel, times the paint weight.
    pub pixel: u64,
    /// Per segment a band looks at and leaves out because it does not reach
    /// the band: one compare of its rows. Not part of [`Admitted::work`];
    /// only the cost of a band ([`Admitted::band_work`]) has it.
    pub filter: u64,
}

impl Calibration {
    /// The weights the limits are set against.
    pub const REFERENCE: Calibration = Calibration {
        op: 946_632,
        segment: 3_255,
        scan_row: 211,
        pixel: 702,
        filter: 200,
    };

    /// Nanoseconds for these counts, rounded up. Checked, so a refusal and not
    /// a wrap.
    fn nanos(&self, ops: u128, segments: u128, scan: u128, shade: u128) -> Option<u128> {
        let hundredths = ops
            .checked_mul(u128::from(self.op))?
            .checked_add(segments.checked_mul(u128::from(self.segment))?)?
            .checked_add(scan.checked_mul(u128::from(self.scan_row))?)?
            .checked_add(shade.checked_mul(u128::from(self.pixel))?)?;
        hundredths.checked_add(99).map(|h| h / 100)
    }
}

/// What an admitted list can cost. Every figure is an upper bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Admitted {
    /// Ops in the list.
    pub ops: u64,
    /// Path elements in the list.
    pub elements: u64,
    /// Segments after flattening and stroking, all ops.
    pub segments: u64,
    /// Segments of the largest op.
    pub max_op_segments: u64,
    /// Rows the segments can span in all (the scan).
    pub scan_rows: u64,
    /// Painted pixels times the paint weight, all ops (a gradient pixel counts
    /// for `1 + stops`).
    pub shade_units: u64,
    /// The most shade units in any one row, which is every op's width at once: what
    /// one row adds to a band.
    pub shade_row_units: u64,
    /// The estimated time to draw the whole list, in nanoseconds of the
    /// reference core: [`Calibration`] times the counts above.
    pub work: u64,
    /// Rows of the block the list is drawn into.
    pub height: u32,
    /// Where the list is drawn.
    pub placement: Placement,
    /// Bytes the draw can hold at once.
    pub bytes: u64,
    /// The most segments that can meet `1 << k` consecutive rows, for each `k`:
    /// what a band sorts, since it is given only the segments that reach it.
    reach: [u64; reach::LEN],
}

impl Admitted {
    /// An upper bound on the segments that meet any one band of `rows` rows.
    #[must_use]
    pub fn reach(&self, rows: u32) -> u64 {
        if rows == 0 {
            return 0;
        }
        if rows >= self.height {
            return self.segments;
        }
        let k = rows.next_power_of_two().trailing_zeros() as usize;
        self.reach.get(k).copied().unwrap_or(self.segments)
    }

    /// An upper bound on the work, in nanoseconds of the reference core, of
    /// drawing any one band of `rows` rows of this list, for a scheduler that
    /// sizes tiles to fit a frame.
    ///
    /// A band looks at every segment once ([`Calibration::filter`]) and gives
    /// the rasterizer only those that reach it, so it clips and sorts no more
    /// than [`Admitted::reach`] of them; it scans no more rows than the whole
    /// list does, and none of its segments spans more than `rows` of them; and
    /// it shades `rows` rows, each at most as wide as every op together. So
    /// `bands * band_work(rows)` is what slicing costs in the worst case, and a
    /// slice of the whole block (`rows` = its height) costs about
    /// [`Admitted::work`]. It assumes a rasterizer that skips the rows outside
    /// the band; one that fills everything it is given and drops the spans
    /// outside costs the whole scan in every band. Saturates at `u64::MAX`,
    /// which is too much for any band.
    #[must_use]
    pub fn band_work(&self, rows: u32) -> u64 {
        let reach = u128::from(self.reach(rows));
        let rows = u128::from(rows);
        let scan = u128::from(self.scan_rows).min(reach * rows);
        let shade = u128::from(self.shade_row_units) * rows;
        let c = &Calibration::REFERENCE;
        let work = c
            .nanos(u128::from(self.ops), reach, scan, shade)
            .and_then(|w| {
                let seen = u128::from(self.segments).checked_mul(u128::from(c.filter))?;
                w.checked_add(seen.div_ceil(100))
            })
            .unwrap_or(u128::MAX);
        u64::try_from(work).unwrap_or(u64::MAX)
    }

    /// The most the whole block can cost drawn in bands of `rows` rows, in
    /// nanoseconds of the reference core: [`Admitted::band_work`] for each of the
    /// `ceil(height / rows)` bands (the last may be shorter, which only
    /// lowers it). A scheduler refuses a banding whose total passes
    /// [`Limits::max_work`] before it draws anything. Zero rows can never draw
    /// the block, so they cost `u64::MAX`; the product saturates there too.
    #[must_use]
    pub fn banded_work(&self, rows: u32) -> u64 {
        if rows == 0 {
            return u64::MAX;
        }
        let bands = u64::from(self.height.div_ceil(rows));
        bands.saturating_mul(self.band_work(rows))
    }
}

fn wide(v: u64) -> u128 {
    u128::from(v)
}

fn narrow(v: u128) -> Result<u64, Refused> {
    u64::try_from(v).map_err(|_| Refused::Overflow)
}

/// The bounds of a path's points in raw 24.8, grown by `margin` raw units on
/// every side. A curve lies inside the hull of its control points, so this holds
/// the whole path. `None` for a path with no points.
fn bounds(path: &Path, margin: i64) -> Option<(i64, i64, i64, i64)> {
    let mut b: Option<(i64, i64, i64, i64)> = None;
    let mut add = |x: Fx, y: Fx| {
        let (x, y) = (i64::from(x.raw()), i64::from(y.raw()));
        b = Some(match b {
            None => (x, y, x, y),
            Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
        });
    };
    for el in path.elements() {
        use crate::list::PathEl::{Close, CubicTo, LineTo, MoveTo, QuadTo};
        match *el {
            MoveTo(p) | LineTo(p) => add(p.x, p.y),
            QuadTo(c, p) => {
                add(c.x, c.y);
                add(p.x, p.y);
            }
            CubicTo(c1, c2, p) => {
                add(c1.x, c1.y);
                add(c2.x, c2.y);
                add(p.x, p.y);
            }
            Close => {}
        }
    }
    b.map(|(x0, y0, x1, y1)| (x0 - margin, y0 - margin, x1 + margin, y1 + margin))
}

/// Whole pixels `[lo, hi)` a raw 24.8 span covers, clipped to `0..limit`.
fn pixels(lo: i64, hi: i64, limit: u32) -> u64 {
    let shift = crate::fixed::FRAC_BITS;
    let first = (lo >> shift).max(0);
    let last = ((hi + (1_i64 << shift) - 1) >> shift).min(i64::from(limit));
    u64::try_from(last - first).unwrap_or(0)
}

/// How far a stroke's outline can reach beyond the centre line, in raw 24.8:
/// half the width times the reach of the join and cap: the miter limit (at least
/// two) for a miter join, else two for a square cap (the square root of two,
/// rounded up) and one for the rest.
pub(crate) fn stroke_margin(style: &StrokeStyle) -> i64 {
    // Wide, so no width or miter limit can wrap it, however large a list asks
    // for: the result is capped at an `i64` and the pixel span then clips it.
    let half = (i128::from(style.width().raw()) + 1) / 2;
    let one = 1_i128 << crate::fixed::FRAC_BITS;
    let reach = match (style.join(), style.cap()) {
        (Join::Miter, _) => i128::from(style.miter_limit().raw()).max(2 * one),
        (_, Cap::Square) => 2 * one,
        _ => one,
    };
    // Round up, and one raw unit more: a miter tip or a point on a round join
    // is rounded to the grid and can land one unit past the exact reach, and a
    // margin short by that can lose a row or column.
    i64::try_from(((half * reach + one - 1) >> crate::fixed::FRAC_BITS) + 1).unwrap_or(i64::MAX / 4)
}

/// Rows the segments of `op` can span in all: the work of scanning them, which
/// is much less than every segment spanning every row the op touches.
///
/// A flattened piece of a line or curve has its points on that element, so the
/// pieces' vertical steps add up to no more than the vertical length of the
/// element's control polygon (the curve is inside it); a piece spans at most one
/// row more than its step. The edges that close a subpath each span at most the
/// rows the op touches. A stroke's two side edges per piece span as the piece
/// does, and every other outline segment (ends, joins, caps) spans at most the
/// stroke's reach each way. The smaller of this and the loose bound is used.
fn scan_rows(op: &Op, tol: Fx, op_segments: u128, margin: i64, rows: u64) -> u128 {
    use crate::list::PathEl::{Close, CubicTo, LineTo, MoveTo, QuadTo};
    let one = 1_i128 << crate::fixed::FRAC_BITS;
    let rows_of = |dy: i128| (dy + one - 1) / one;
    let mut total: i128 = 0;
    let mut start: Option<Point> = None;
    let mut cur: Option<Point> = None;
    let element = |cur: Option<Point>, ys: &[Fx], n: u64| {
        let mut dy: i128 = 0;
        let mut last = cur.map(|p| p.y);
        for y in ys {
            dy += last.map_or(i128::from(rows) * one, |l| {
                (i128::from(y.raw()) - i128::from(l.raw())).abs()
            });
            last = Some(*y);
        }
        rows_of(dy) + i128::from(n)
    };
    for el in op.path().elements() {
        match *el {
            MoveTo(p) => {
                total += i128::from(rows);
                start = Some(p);
                cur = Some(p);
            }
            LineTo(p) => {
                total += element(cur, &[p.y], 1);
                cur = Some(p);
            }
            QuadTo(c, p) => {
                let n = cur.map_or(0, |p0| crate::flatten::quad_segments(p0, c, p, tol));
                total += element(cur, &[c.y, p.y], u64::from(n));
                cur = Some(p);
            }
            CubicTo(c1, c2, p) => {
                let n = cur.map_or(0, |p0| crate::flatten::cubic_segments(p0, c1, c2, p, tol));
                total += element(cur, &[c1.y, c2.y, p.y], u64::from(n));
                cur = Some(p);
            }
            Close => {
                total += 2 * i128::from(rows);
                cur = start;
            }
        }
    }
    let total = u128::try_from(total).unwrap_or(u128::MAX);
    match op {
        Op::Fill { .. } => total,
        Op::Stroke { .. } => {
            let reach = u128::try_from(rows_of(i128::from(margin)) * 2 + 2).unwrap_or(u128::MAX);
            total
                .saturating_mul(2)
                .saturating_add(op_segments.saturating_mul(reach))
        }
    }
}

fn paint_weight(paint: &Paint) -> u128 {
    match paint {
        Paint::Solid(_) => 1,
        Paint::Linear(g) => 1 + wide(g.stops().len() as u64),
    }
}

/// Cost `list` for a draw by `raster`, or say why it is refused. Nothing is
/// drawn, flattened or allocated on the way.
///
/// # Errors
///
/// The first [`Refused`] reason found, in the order of its variants.
pub fn admit(
    list: &DisplayList,
    raster: &dyn Rasterizer,
    limits: &Limits,
) -> Result<Admitted, Refused> {
    let size = list.size();
    if wide(list.ops().len() as u64) > wide(limits.max_ops) {
        return Err(Refused::TooManyOps);
    }
    let mut elements: u128 = 0;
    let mut segments: u128 = 0;
    let mut scan_total: u128 = 0;
    let mut shade_total: u128 = 0;
    let mut shade_row: u128 = 0;
    let mut biggest: u128 = 0;
    let c = &Calibration::REFERENCE;
    let ops = wide(list.ops().len() as u64);
    for op in list.ops() {
        elements += wide(op.path().elements().len() as u64);
        if elements > wide(limits.max_elements) {
            return Err(Refused::TooManyElements);
        }
        let (op_segments, margin) = match op {
            Op::Fill { path, .. } => (wide(fill_segment_bound(path, limits.tolerance)), 0),
            Op::Stroke { path, style, .. } => (
                wide(stroke_segment_bound(path, style, limits.tolerance)),
                stroke_margin(style),
            ),
        };
        if op_segments > wide(limits.max_op_segments) {
            return Err(Refused::OpTooComplex);
        }
        segments += op_segments;
        if segments > wide(limits.max_segments) {
            return Err(Refused::TooManySegments);
        }
        biggest = biggest.max(op_segments);
        let (cols, rows) = match bounds(op.path(), margin) {
            Some((x0, y0, x1, y1)) => (pixels(x0, x1, size.width()), pixels(y0, y1, size.height())),
            None => (0, 0),
        };
        let loose = op_segments
            .checked_mul(wide(rows))
            .ok_or(Refused::Overflow)?;
        let scan = loose.min(scan_rows(op, limits.tolerance, op_segments, margin, rows));
        let per_row = wide(cols)
            .checked_mul(paint_weight(op.paint()))
            .ok_or(Refused::Overflow)?;
        let shade = per_row.checked_mul(wide(rows)).ok_or(Refused::Overflow)?;
        scan_total = scan_total.checked_add(scan).ok_or(Refused::Overflow)?;
        shade_total = shade_total.checked_add(shade).ok_or(Refused::Overflow)?;
        shade_row = shade_row.checked_add(per_row).ok_or(Refused::Overflow)?;
        let so_far = c
            .nanos(ops, segments, scan_total, shade_total)
            .ok_or(Refused::Overflow)?;
        if so_far > wide(limits.max_work) {
            return Err(Refused::OverWork);
        }
    }
    let work = narrow(
        c.nanos(ops, segments, scan_total, shade_total)
            .ok_or(Refused::Overflow)?,
    )?;
    let placement = if work <= limits.inline_work {
        Placement::Inline
    } else {
        Placement::Tiled
    };
    let biggest = narrow(biggest)?;
    let reach = match placement {
        Placement::Inline => [narrow(segments)?; reach::LEN],
        Placement::Tiled => reach::table(list, limits.tolerance, narrow(segments)?),
    };
    let bytes = memory(size, biggest, narrow(segments)?, placement, raster)?;
    if bytes > limits.max_bytes {
        return Err(Refused::OverMemory);
    }
    Ok(Admitted {
        ops: list.ops().len() as u64,
        elements: narrow(elements)?,
        segments: narrow(segments)?,
        max_op_segments: biggest,
        scan_rows: narrow(scan_total)?,
        shade_units: narrow(shade_total)?,
        shade_row_units: narrow(shade_row)?,
        work,
        height: size.height(),
        placement,
        bytes,
        reach,
    })
}

/// What a `Vec` that grows by pushing can hold beyond the elements it was
/// charged for: its capacity can reach twice its length.
const VEC_SLACK: u128 = 2;

/// The bytes a draw of `size` can hold: the surface, the segment vectors a draw
/// keeps with the slack growing a vector can leave, and the rasterizer's scratch
/// for the clipped segments.
///
/// An inline draw does one op at a time: the outline of the largest op, and its
/// clipped copy, which the clip cuts a segment into at most [`MAX_PIECES`] of. A
/// tiled draw is prepared once and keeps the clipped segments of every op
/// between bands, besides the outline of the one op it is preparing.
fn memory(
    size: Size,
    biggest: u64,
    all: u64,
    placement: Placement,
    raster: &dyn Rasterizer,
) -> Result<u64, Refused> {
    let clipped_biggest = wide(biggest)
        .checked_mul(wide(MAX_PIECES))
        .ok_or(Refused::Overflow)?;
    let held = match placement {
        Placement::Inline => clipped_biggest,
        Placement::Tiled => wide(all)
            .checked_mul(wide(MAX_PIECES))
            .ok_or(Refused::Overflow)?,
    };
    let segment_bytes = wide(biggest)
        .checked_add(held)
        .and_then(|n| n.checked_mul(VEC_SLACK))
        .and_then(|n| n.checked_mul(wide(std::mem::size_of::<Segment>() as u64)))
        .ok_or(Refused::Overflow)?;
    let scratch = raster.scratch_bytes(size, narrow(clipped_biggest)?);
    let total = wide(Surface::bytes(size))
        .checked_add(segment_bytes)
        .and_then(|t| t.checked_add(wide(scratch)))
        .ok_or(Refused::Overflow)?;
    narrow(total)
}

/// The work one producer has had admitted in the last second, so that
/// resubmitting drawings cannot pin a core. It is a sliding window (the budget
/// crate's [`lumen_budget::RateLimit`]) of the estimated work of admitted lists,
/// in nanoseconds of the reference core.
#[derive(Debug, Clone)]
pub struct WorkMeter {
    rate: lumen_budget::RateLimit,
}

impl WorkMeter {
    /// A meter for a producer allowed `per_sec` of work in any second, which is
    /// [`Limits::producer_work_per_sec`].
    #[must_use]
    pub fn new(per_sec: u64) -> WorkMeter {
        WorkMeter {
            rate: lumen_budget::RateLimit::new(per_sec),
        }
    }

    /// Count the work of an admitted list at `now_ms`, or refuse it with
    /// [`Refused::ProducerBusy`] and count nothing. A list whose work is more
    /// than a whole second's allowance can never pass; set
    /// [`Limits::producer_work_per_sec`] at least as high as
    /// [`Limits::max_work`] to avoid that.
    ///
    /// # Errors
    ///
    /// [`Refused::ProducerBusy`] when the producer has no room.
    pub fn take(&mut self, now_ms: u64, admitted: &Admitted) -> Result<(), Refused> {
        if self.rate.try_take(now_ms, admitted.work) {
            Ok(())
        } else {
            Err(Refused::ProducerBusy)
        }
    }
}

/// Why the memory could not be charged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChargeError {
    /// The ledger refused the reservation.
    Denied(Denied),
}

impl std::fmt::Display for ChargeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ChargeError::Denied(d) => {
                write!(f, "the document budget refused the reservation: {d:?}")
            }
        }
    }
}

impl std::error::Error for ChargeError {}

/// A reservation on the document's ledger, given back when it is dropped.
///
/// The ledger's own [`Ticket`] is not released by dropping it, so this keeps
/// the ticket next to a shared handle on the ledger and releases it in `Drop`.
/// A release that fails (a ticket the ledger does not recognise) cannot be
/// reported from `Drop`; the ledger's accounting is then left as it was, never
/// below what is held.
#[derive(Debug)]
pub struct Charge {
    ledger: Arc<Mutex<Ledger>>,
    ticket: Option<Ticket>,
}

impl Charge {
    /// Reserve `amount` of `resource` for `who` on `ledger`.
    ///
    /// # Errors
    ///
    /// [`ChargeError::Denied`] when the ledger refuses; nothing is held then.
    pub fn new(
        ledger: &Arc<Mutex<Ledger>>,
        resource: Resource,
        who: Claimant,
        amount: u64,
    ) -> Result<Charge, ChargeError> {
        let ticket = ledger
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .reserve(resource, who, amount)
            .map_err(ChargeError::Denied)?;
        Ok(Charge {
            ledger: Arc::clone(ledger),
            ticket: Some(ticket),
        })
    }

    /// What the charge holds.
    #[must_use]
    pub fn amount(&self) -> u64 {
        self.ticket.as_ref().map_or(0, Ticket::amount)
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        if let Some(ticket) = self.ticket.take() {
            // Nothing to do with a failure here: the ledger left its books as
            // they were. The tests prove the normal path.
            let _released: Result<(), ReleaseError> = self
                .ledger
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .release(ticket);
        }
    }
}

/// An admitted list whose memory is paid for. The reservation is released when
/// this is dropped, so a draw that holds it can never outlive its charge.
#[derive(Debug)]
pub struct Charged {
    admitted: Admitted,
    _charge: Charge,
}

impl Charged {
    /// What was admitted.
    #[must_use]
    pub const fn admitted(&self) -> &Admitted {
        &self.admitted
    }
}

impl Admitted {
    /// Charge this draw's [`Admitted::bytes`] to `resource` on `ledger` for
    /// `who`, before the draw allocates anything.
    ///
    /// # Errors
    ///
    /// [`ChargeError::Denied`] when the ledger refuses.
    pub fn charge(
        self,
        ledger: &Arc<Mutex<Ledger>>,
        resource: Resource,
        who: Claimant,
    ) -> Result<Charged, ChargeError> {
        let charge = Charge::new(ledger, resource, who, self.bytes)?;
        Ok(Charged {
            admitted: self,
            _charge: charge,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::list::{FillRule, Gradient, Rgba8, Stop};
    use crate::{CoverageSink, Point, RasterError};
    use std::cell::Cell;

    type Test = Result<(), Box<dyn std::error::Error>>;

    /// A rasterizer that must never be asked to draw: admission runs first.
    struct NeverDraws {
        asked: Cell<u32>,
        filled: Cell<bool>,
    }

    impl Rasterizer for NeverDraws {
        fn scratch_bytes(&self, size: Size, segments: u64) -> u64 {
            self.asked.set(self.asked.get() + 1);
            size.pixels() / 8 + segments * 8
        }

        fn fill(
            &mut self,
            _: Size,
            _: &[Segment],
            _: FillRule,
            _: &mut dyn CoverageSink,
        ) -> Result<(), RasterError> {
            self.filled.set(true);
            Err(RasterError::BadInput)
        }
    }

    fn raster() -> NeverDraws {
        NeverDraws {
            asked: Cell::new(0),
            filled: Cell::new(false),
        }
    }

    fn block(w: u32, h: u32) -> Result<Size, crate::geom::BadSize> {
        Size::new(w, h)
    }

    fn red() -> Paint {
        Paint::Solid(Rgba8::new(255, 0, 0, 255))
    }

    fn rect_op(x: i32, y: i32, w: i32, h: i32) -> Op {
        let mut path = Path::new();
        path.rect(
            Fx::from_px(x),
            Fx::from_px(y),
            Fx::from_px(w),
            Fx::from_px(h),
        );
        Op::Fill {
            path,
            rule: FillRule::NonZero,
            paint: red(),
        }
    }

    fn curvy(n: usize, span: i32) -> Path {
        let mut p = Path::new();
        p.move_to(Point::px(0, 0));
        for i in 0..n {
            let k = i32::try_from(i % 7).unwrap_or(0);
            p.cubic_to(
                Point::px(span, k),
                Point::px(-span, span),
                Point::px(k, -span),
            );
        }
        p
    }

    #[test]
    fn the_stroke_reach_is_rounded_up_so_no_row_or_column_is_lost() -> Test {
        let r = raster();
        let size = block(100, 100)?;
        // Half the width is 192 raw and the miter limit 769 raw, so a miter
        // reaches 576.75 raw: a line at x = 192 raw touches pixels up to
        // 768.75 raw, which is four columns, not three.
        let mut path = Path::new();
        path.move_to(Point::new(Fx::from_raw(192), Fx::from_px(10)));
        path.line_to(Point::new(Fx::from_raw(192), Fx::from_px(20)));
        let style = StrokeStyle::new(Fx::from_raw(384), Join::Miter, Fx::from_raw(769), Cap::Butt)?;
        let list = DisplayList::new(
            size,
            vec![Op::Stroke {
                path,
                style,
                paint: red(),
            }],
        );
        let a = admit(&list, &r, &Limits::proposed())?;
        // Rows 7..23 (the line from 10 to 20 grown by 577 raw each way) and four
        // columns: the shading term is exactly 4 * 16.
        let rows = 16;
        let op = &list.ops()[0];
        let scan = scan_rows(
            op,
            Limits::proposed().tolerance,
            u128::from(a.segments),
            stroke_margin(&style),
            rows,
        );
        assert_eq!(a.shade_units, 4 * rows);
        assert_eq!(u128::from(a.scan_rows), scan);
        Ok(())
    }

    #[test]
    fn the_widest_stroke_with_the_largest_miter_limit_allowed_does_not_wrap() -> Test {
        let r = raster();
        let size = block(16_384, 16_384)?;
        let mut path = Path::new();
        path.move_to(Point::new(Fx::MIN, Fx::MIN));
        path.line_to(Point::new(Fx::MAX, Fx::MAX));
        path.line_to(Point::new(Fx::MIN, Fx::MAX));
        // The widest width and the largest miter limit a style accepts. (When the
        // style stops capping them, this moves to `Fx::MAX` for both; the margin
        // is computed in 128 bits so that needs no other change.)
        let style = StrokeStyle::new(Fx::from_px(256), Join::Miter, Fx::from_px(64), Cap::Square)?;
        let list = DisplayList::new(
            size,
            vec![Op::Stroke {
                path,
                style,
                paint: red(),
            }],
        );
        let limits = Limits {
            max_op_segments: u64::MAX,
            max_segments: u64::MAX,
            max_work: u64::MAX,
            max_bytes: u64::MAX,
            ..Limits::proposed()
        };
        let a = admit(&list, &r, &limits)?;
        // Everything reaches the whole block: every row and column is touched.
        let pixels = size.pixels();
        assert!(a.work >= a.segments * 16_384 + pixels);
        assert_eq!(stroke_margin(&style), 128 * 64 * 256 + 1);
        Ok(())
    }

    /// Rows a flattened or stroked segment touches, summed.
    fn rows_touched(segments: &[Segment], height: i64) -> u128 {
        segments
            .iter()
            .map(|s| {
                let (a, b) = (i64::from(s.p0.y.raw()), i64::from(s.p1.y.raw()));
                let (lo, hi) = (a.min(b) >> 8, a.max(b) >> 8);
                let (lo, hi) = (lo.clamp(0, height), (hi + 1).clamp(0, height));
                u128::try_from(hi - lo).unwrap_or(0)
            })
            .sum()
    }

    #[test]
    fn the_scan_bound_covers_the_rows_the_segments_really_touch() -> Test {
        let size = block(200, 24)?;
        let mut rng = Lcg(11);
        let tol = Limits::proposed().tolerance;
        for case in 0..300 {
            let n = usize::try_from(rng.next(12)).unwrap_or(1) + 1;
            let span = i32::try_from(rng.next(400)).unwrap_or(1) + 1;
            let mut path = Path::new();
            path.move_to(Point::px(0, 0));
            for i in 0..n {
                let (a, b) = (
                    i32::try_from(rng.next(300)).unwrap_or(0) - 50,
                    i32::try_from(rng.next(60)).unwrap_or(0) - 20,
                );
                match i % 3 {
                    0 => path.line_to(Point::px(a, b)),
                    1 => path.quad_to(Point::px(b, span), Point::px(a, b)),
                    _ => path.cubic_to(Point::px(span, b), Point::px(a, -span), Point::px(b, a)),
                }
            }
            if case % 2 == 0 {
                path.close();
            }
            // Fill.
            let mut flat = Vec::new();
            crate::flatten::flatten_fill(&path, tol, &mut flat);
            let fill = Op::Fill {
                path: path.clone(),
                rule: FillRule::NonZero,
                paint: red(),
            };
            let segs = wide(fill_segment_bound(&path, tol));
            let rows = u64::from(size.height());
            let bound = scan_rows(&fill, tol, segs, 0, rows);
            assert!(
                bound >= rows_touched(&flat, i64::from(size.height())),
                "fill case {case}"
            );
            // Stroke.
            let style = StrokeStyle::new(
                Fx::from_px(1 + i32::try_from(rng.next(20)).unwrap_or(0)),
                Join::Round,
                Fx::from_px(4),
                Cap::Round,
            )?;
            let mut out = Vec::new();
            crate::stroke::stroke(&path, &style, tol, &mut out);
            let stroke_op = Op::Stroke {
                path: path.clone(),
                style,
                paint: red(),
            };
            let segs = wide(stroke_segment_bound(&path, &style, tol));
            let bound = scan_rows(&stroke_op, tol, segs, stroke_margin(&style), rows);
            assert!(
                bound >= rows_touched(&out, i64::from(size.height())),
                "stroke case {case}"
            );
        }
        Ok(())
    }

    #[test]
    fn the_memory_covers_both_segment_vectors_and_their_slack() -> Test {
        let size = block(200, 24)?;
        let list = DisplayList::new(size, vec![rect_op(0, 0, 50, 10)]);
        let r = raster();
        let a = admit(&list, &r, &Limits::proposed())?;
        let seg = std::mem::size_of::<Segment>() as u64;
        let clipped = a.max_op_segments * MAX_PIECES;
        let expected = Surface::bytes(size)
            + (a.max_op_segments + clipped) * 2 * seg
            + (size.pixels() / 8 + clipped * 8);
        assert_eq!(a.bytes, expected);
        Ok(())
    }

    #[test]
    fn an_empty_list_costs_only_the_surface() -> Test {
        let r = raster();
        let size = block(200, 24)?;
        let a = admit(&DisplayList::new(size, vec![]), &r, &Limits::proposed())?;
        assert_eq!(a.ops, 0);
        assert_eq!(a.segments, 0);
        assert_eq!(a.work, 0);
        assert_eq!(a.bytes, Surface::bytes(size) + size.pixels() / 8);
        Ok(())
    }

    #[test]
    fn the_cost_is_worked_out_before_anything_is_drawn() -> Test {
        let r = raster();
        let list = DisplayList::new(block(200, 24)?, vec![rect_op(0, 0, 50, 10)]);
        let a = admit(&list, &r, &Limits::proposed())?;
        // The rasterizer was asked for its scratch bound and never to fill.
        assert_eq!(r.asked.get(), 1);
        assert!(!r.filled.get());
        assert!(a.segments > 0 && a.work > a.segments);
        Ok(())
    }

    #[test]
    fn work_is_segments_times_rows_plus_pixels() -> Test {
        let r = raster();
        let list = DisplayList::new(block(100, 100)?, vec![rect_op(10, 10, 20, 30)]);
        let a = admit(&list, &r, &Limits::proposed())?;
        // A rect is a move, three lines and a close: 1 + 3 + 2 closing edges.
        assert_eq!(a.segments, 6);
        // Scan rows: the move's closing edge (30 rows), the three lines (one row
        // each, and the 30 the long side steps), and the close's two edges
        // (30 rows each) = 30 + (1 + 31 + 1) + 60. That is less than the six
        // segments each spanning all 30 rows. Columns 10..30 = 20, solid = 1.
        assert_eq!((a.scan_rows, a.shade_units), (123, 600));
        let ns = Calibration::REFERENCE
            .nanos(1, 6, 123, 600)
            .ok_or(Refused::Overflow)?;
        assert_eq!(u128::from(a.work), ns);
        Ok(())
    }

    #[test]
    fn a_path_outside_the_block_costs_no_scan_or_shading() -> Test {
        let r = raster();
        let list = DisplayList::new(block(100, 100)?, vec![rect_op(500, 500, 20, 30)]);
        let a = admit(&list, &r, &Limits::proposed())?;
        assert_eq!((a.scan_rows, a.shade_units), (0, 0));
        Ok(())
    }

    #[test]
    fn a_gradient_costs_more_per_pixel_than_a_solid() -> Test {
        let r = raster();
        let size = block(100, 100)?;
        let solid = DisplayList::new(size, vec![rect_op(0, 0, 100, 100)]);
        let g = Gradient::new(
            Point::px(0, 0),
            Point::px(100, 0),
            &[
                Stop {
                    offset: 0,
                    color: Rgba8::new(0, 0, 0, 255),
                },
                Stop {
                    offset: 65535,
                    color: Rgba8::new(255, 255, 255, 255),
                },
            ],
        )?;
        let mut path = Path::new();
        path.rect(Fx::ZERO, Fx::ZERO, Fx::from_px(100), Fx::from_px(100));
        let grad = DisplayList::new(
            size,
            vec![Op::Fill {
                path,
                rule: FillRule::NonZero,
                paint: Paint::Linear(g),
            }],
        );
        let a = admit(&solid, &r, &Limits::proposed())?;
        let b = admit(&grad, &r, &Limits::proposed())?;
        assert_eq!(b.shade_units - a.shade_units, 2 * 100 * 100);
        Ok(())
    }

    #[test]
    fn a_stroke_costs_more_than_the_same_fill_and_reaches_further() -> Test {
        let r = raster();
        let size = block(100, 100)?;
        let mut path = Path::new();
        path.move_to(Point::px(10, 10));
        path.line_to(Point::px(90, 10));
        let fill = DisplayList::new(
            size,
            vec![Op::Fill {
                path: path.clone(),
                rule: FillRule::NonZero,
                paint: red(),
            }],
        );
        let style = StrokeStyle::new(Fx::from_px(8), Join::Round, Fx::from_px(10), Cap::Round)?;
        let stroke = DisplayList::new(
            size,
            vec![Op::Stroke {
                path,
                style,
                paint: red(),
            }],
        );
        let a = admit(&fill, &r, &Limits::proposed())?;
        let b = admit(&stroke, &r, &Limits::proposed())?;
        assert!(b.segments > a.segments);
        assert!(b.work > a.work);
        Ok(())
    }

    /// A polyline of `n` pseudo-random points over `size`, stroked with round
    /// joins and caps.
    fn round_polyline(n: usize, seed: u64, size: Size) -> Result<Op, crate::list::ListError> {
        let mut path = Path::new();
        let mut state = seed;
        let mut next = |bound: u32| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            i32::try_from((state >> 33) % u64::from(bound)).unwrap_or(0)
        };
        path.move_to(Point::px(next(size.width()), next(size.height())));
        for _ in 1..n {
            path.line_to(Point::px(next(size.width()), next(size.height())));
        }
        let style = StrokeStyle::new(Fx::from_px(3), Join::Round, Fx::from_raw(1024), Cap::Round)?;
        Ok(Op::Stroke {
            path,
            style,
            paint: red(),
        })
    }

    #[test]
    fn a_long_round_join_polyline_is_admitted_by_the_proposed_limits() -> Test {
        let r = raster();
        let size = block(1600, 384)?;
        let limits = Limits::proposed();
        // A polyline of this many points is routine for a chart or a map; the
        // per-op count cap is a backstop, and the work is the bound.
        for (n, seed) in [(3_000, 1), (12_000, 2), (12_000, 3), (24_000, 4)] {
            let list = DisplayList::new(size, vec![round_polyline(n, seed, size)?]);
            let a = admit(&list, &r, &limits).map_err(|e| format!("{n} points: {e:?}"))?;
            assert!(a.work <= limits.max_work, "{n} points: work {}", a.work);
        }
        Ok(())
    }

    #[test]
    fn over_budget_lists_are_refused_whole() -> Test {
        let r = raster();
        let size = block(200, 24)?;
        let tight = Limits {
            max_ops: 2,
            ..Limits::proposed()
        };
        let three = DisplayList::new(
            size,
            vec![
                rect_op(0, 0, 1, 1),
                rect_op(0, 0, 1, 1),
                rect_op(0, 0, 1, 1),
            ],
        );
        assert_eq!(admit(&three, &r, &tight), Err(Refused::TooManyOps));

        let one = DisplayList::new(size, vec![rect_op(0, 0, 200, 24)]);
        let few = Limits {
            max_op_segments: 2,
            ..Limits::proposed()
        };
        assert_eq!(admit(&one, &r, &few), Err(Refused::OpTooComplex));
        let low = Limits {
            max_work: 10,
            ..Limits::proposed()
        };
        assert_eq!(admit(&one, &r, &low), Err(Refused::OverWork));
        let small = Limits {
            max_bytes: 1000,
            ..Limits::proposed()
        };
        assert_eq!(admit(&one, &r, &small), Err(Refused::OverMemory));
        let elems = Limits {
            max_elements: 3,
            ..Limits::proposed()
        };
        assert_eq!(admit(&one, &r, &elems), Err(Refused::TooManyElements));
        let segs = Limits {
            max_segments: 3,
            max_op_segments: 100,
            ..Limits::proposed()
        };
        assert_eq!(admit(&one, &r, &segs), Err(Refused::TooManySegments));
        Ok(())
    }

    #[test]
    fn extreme_coordinates_and_huge_paths_never_wrap() -> Test {
        let r = raster();
        let size = block(16_384, 16_384)?;
        let mut p = Path::new();
        p.move_to(Point::new(Fx::MIN, Fx::MIN));
        for _ in 0..50_000 {
            p.cubic_to(
                Point::new(Fx::MAX, Fx::MIN),
                Point::new(Fx::MIN, Fx::MAX),
                Point::new(Fx::MAX, Fx::MAX),
            );
        }
        let list = DisplayList::new(
            size,
            vec![Op::Fill {
                path: p,
                rule: FillRule::EvenOdd,
                paint: red(),
            }],
        );
        // Far over any limit, and refused with a reason; a wrapped multiply
        // would have admitted it.
        let huge = Limits {
            max_ops: u64::MAX,
            max_elements: u64::MAX,
            max_op_segments: u64::MAX,
            max_segments: u64::MAX,
            max_work: u64::MAX,
            max_bytes: u64::MAX,
            ..Limits::proposed()
        };
        let work = admit(&list, &r, &huge)?.work;
        assert!(work > Limits::proposed().max_work);
        assert!(admit(&list, &r, &Limits::proposed()).is_err());
        Ok(())
    }

    /// A small deterministic generator for bounded shapes (not a fuzzer: a fixed
    /// sequence over a bounded space).
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self, below: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (self.0 >> 33) % below.max(1)
        }
    }

    #[test]
    fn the_segment_bound_covers_what_flattening_gives() -> Test {
        let r = raster();
        let size = block(200, 24)?;
        let mut rng = Lcg(7);
        for _ in 0..200 {
            let n = usize::try_from(rng.next(20)).unwrap_or(1) + 1;
            let span = i32::try_from(rng.next(3000)).unwrap_or(1) + 1;
            let path = curvy(n, span);
            let mut flat = Vec::new();
            crate::flatten::flatten_fill(&path, Limits::proposed().tolerance, &mut flat);
            let list = DisplayList::new(
                size,
                vec![Op::Fill {
                    path,
                    rule: FillRule::NonZero,
                    paint: red(),
                }],
            );
            let limits = Limits {
                max_op_segments: u64::MAX,
                max_segments: u64::MAX,
                max_work: u64::MAX,
                max_bytes: u64::MAX,
                ..Limits::proposed()
            };
            let a = admit(&list, &r, &limits)?;
            assert!(a.segments >= flat.len() as u64);
        }
        Ok(())
    }

    #[test]
    fn adding_an_op_never_lowers_the_cost() -> Test {
        let r = raster();
        let size = block(200, 24)?;
        let limits = Limits {
            max_work: u64::MAX,
            ..Limits::proposed()
        };
        let mut ops = Vec::new();
        let mut last = admit(&DisplayList::new(size, ops.clone()), &r, &limits)?;
        let mut rng = Lcg(3);
        for _ in 0..50 {
            let x = i32::try_from(rng.next(300)).unwrap_or(0) - 50;
            let y = i32::try_from(rng.next(60)).unwrap_or(0) - 10;
            ops.push(rect_op(x, y, 40, 8));
            let now = admit(&DisplayList::new(size, ops.clone()), &r, &limits)?;
            assert!(
                now.work >= last.work && now.segments >= last.segments && now.bytes >= last.bytes
            );
            last = now;
        }
        Ok(())
    }

    fn ledger() -> Arc<Mutex<Ledger>> {
        Arc::new(Mutex::new(Ledger::new()))
    }

    fn used(l: &Arc<Mutex<Ledger>>, r: Resource) -> u64 {
        l.lock().unwrap_or_else(PoisonError::into_inner).used(r)
    }

    const WHO: Claimant = Claimant::Producer {
        id: 1,
        sealed: true,
    };

    #[test]
    fn a_charge_is_held_and_released_on_drop() -> Test {
        let l = ledger();
        let r = Resource::DecodedImageBytes;
        let c = Charge::new(&l, r, WHO, 4_000_000)?;
        assert_eq!(c.amount(), 4_000_000);
        assert_eq!(used(&l, r), 4_000_000);
        drop(c);
        assert_eq!(used(&l, r), 0);
        Ok(())
    }

    #[test]
    fn a_denied_charge_holds_nothing_and_room_returns_when_one_drops() -> Test {
        let l = ledger();
        let r = Resource::DecodedImageBytes;
        let half = Resource::DecodedImageBytes.capacity() * 3 / 8;
        let a = Charge::new(&l, r, WHO, half)?;
        let denied = Charge::new(&l, r, WHO, half);
        assert!(matches!(denied, Err(ChargeError::Denied(_))));
        assert_eq!(used(&l, r), half);
        drop(a);
        assert_eq!(used(&l, r), 0);
        // The room is back.
        let again = Charge::new(&l, r, WHO, half)?;
        assert_eq!(used(&l, r), half);
        drop(again);
        assert_eq!(used(&l, r), 0);
        Ok(())
    }

    #[test]
    fn an_admitted_draw_pays_its_bytes_and_gives_them_back() -> Test {
        let l = ledger();
        let r = raster();
        let list = DisplayList::new(block(200, 24)?, vec![rect_op(0, 0, 50, 10)]);
        let admitted = admit(&list, &r, &Limits::proposed())?;
        let res = Resource::DecodedImageBytes;
        let charged = admitted.charge(&l, res, WHO)?;
        assert_eq!(used(&l, res), admitted.bytes);
        assert_eq!(charged.admitted(), &admitted);
        drop(charged);
        assert_eq!(used(&l, res), 0);
        Ok(())
    }

    #[test]
    fn a_charge_is_released_when_the_holder_panics() {
        let l = ledger();
        let res = Resource::DecodedImageBytes;
        let l2 = Arc::clone(&l);
        let joined = std::thread::spawn(move || {
            let _held = Charge::new(&l2, res, WHO, 1_000);
            // A draw that fails part way: the guard unwinds with it.
            std::panic::resume_unwind(Box::new("draw failed"));
        })
        .join();
        assert!(joined.is_err());
        assert_eq!(used(&l, res), 0);
    }

    fn lim(n: u64, tol: i32) -> Limits {
        Limits {
            max_ops: n,
            max_elements: n,
            max_op_segments: n,
            max_segments: n,
            inline_work: n,
            max_work: n,
            producer_work_per_sec: n,
            max_bytes: n,
            tolerance: Fx::from_raw(tol),
        }
    }

    #[test]
    fn a_local_setting_only_raises_and_policy_always_wins() {
        let d = lim(100, 64);
        // No setting, no policy: the defaults.
        assert_eq!(Limits::resolve(d, None, None), d);
        // Local above the default raises; local below it does not lower.
        assert_eq!(Limits::resolve(d, Some(&lim(500, 64)), None).max_work, 500);
        assert_eq!(Limits::resolve(d, Some(&lim(10, 64)), None).max_work, 100);
        // Policy lowers, even below the default, and beats a local raise.
        assert_eq!(Limits::resolve(d, None, Some(&lim(40, 64))).max_work, 40);
        assert_eq!(
            Limits::resolve(d, Some(&lim(500, 64)), Some(&lim(300, 64))).max_work,
            300
        );
        // A policy above the default does not raise it.
        assert_eq!(Limits::resolve(d, None, Some(&lim(900, 64))).max_work, 100);
    }

    #[test]
    fn the_tolerance_resolves_the_other_way_and_has_a_floor() {
        let d = lim(1, 64);
        let t = |l: Limits| l.tolerance.raw();
        // A finer local tolerance is a raise (more work) and is allowed.
        assert_eq!(t(Limits::resolve(d, Some(&lim(1, 32)), None)), 32);
        // A coarser one is not a raise and is ignored.
        assert_eq!(t(Limits::resolve(d, Some(&lim(1, 128)), None)), 64);
        // Policy can force a coarser tolerance, over a finer local one.
        assert_eq!(
            t(Limits::resolve(d, Some(&lim(1, 32)), Some(&lim(1, 96)))),
            96
        );
        // Never finer than the floor, whatever is asked.
        let floor = crate::flatten::MIN_TOLERANCE.raw();
        assert_eq!(t(Limits::resolve(d, Some(&lim(1, 0)), None)), floor);
        assert_eq!(t(Limits::resolve(d, Some(&lim(1, -5)), None)), floor);
    }

    #[test]
    fn the_ceiling_is_the_arithmetic_one_and_still_cannot_wrap() -> Test {
        let r = raster();
        let big = Limits::resolve(Limits::proposed(), Some(&lim(u64::MAX, 64)), None);
        assert_eq!(big.max_work, u64::MAX);
        let size = block(16_384, 16_384)?;
        let mut p = Path::new();
        p.move_to(Point::new(Fx::MIN, Fx::MIN));
        for _ in 0..1_000 {
            p.cubic_to(
                Point::new(Fx::MAX, Fx::MIN),
                Point::new(Fx::MIN, Fx::MAX),
                Point::new(Fx::MAX, Fx::MAX),
            );
        }
        let list = DisplayList::new(
            size,
            vec![Op::Fill {
                path: p,
                rule: FillRule::NonZero,
                paint: red(),
            }],
        );
        // Admitted or refused with a reason, never a wrapped figure.
        match admit(&list, &r, &big) {
            Ok(a) => assert!(a.work > 0),
            Err(why) => assert_eq!(why, Refused::Overflow),
        }
        Ok(())
    }

    #[test]
    fn the_advertised_limits_have_stable_unique_names_and_the_real_values() {
        let l = Limits::proposed();
        let adv = l.advertised();
        assert_eq!(adv.len(), Limits::NAMES.len());
        let names: Vec<&str> = adv.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, Limits::NAMES);
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len());
        assert_eq!(adv[0], ("max_ops", l.max_ops));
        assert_eq!(adv[4], ("inline_work", l.inline_work));
        assert_eq!(adv[5], ("max_work", l.max_work));
        assert_eq!(
            adv[8],
            (
                "tolerance_raw",
                u64::try_from(l.tolerance.raw()).unwrap_or(0)
            )
        );
    }

    #[test]
    fn a_list_over_one_frame_is_tiled_and_over_the_ceiling_is_refused() -> Test {
        let r = raster();
        let size = block(1600, 384)?;
        let list = DisplayList::new(size, vec![rect_op(0, 0, 1600, 384)]);
        let big = admit(&list, &r, &Limits::proposed())?;
        // One big solid fill is a frame or more of shading.
        let frame = Limits {
            inline_work: big.work - 1,
            ..Limits::proposed()
        };
        assert_eq!(admit(&list, &r, &frame)?.placement, Placement::Tiled);
        let roomy = Limits {
            inline_work: big.work,
            ..Limits::proposed()
        };
        assert_eq!(admit(&list, &r, &roomy)?.placement, Placement::Inline);
        let low = Limits {
            max_work: big.work - 1,
            ..Limits::proposed()
        };
        assert_eq!(admit(&list, &r, &low), Err(Refused::OverWork));
        Ok(())
    }

    #[test]
    fn a_tiled_draw_charges_every_outline_and_an_inline_draw_the_largest() -> Test {
        let r = raster();
        let size = block(200, 24)?;
        let list = DisplayList::new(
            size,
            vec![
                rect_op(0, 0, 50, 10),
                rect_op(20, 0, 50, 10),
                rect_op(40, 0, 50, 10),
            ],
        );
        let inline = admit(
            &list,
            &r,
            &Limits {
                inline_work: u64::MAX,
                ..Limits::proposed()
            },
        )?;
        let tiled = admit(
            &list,
            &r,
            &Limits {
                inline_work: 0,
                ..Limits::proposed()
            },
        )?;
        assert_eq!(inline.placement, Placement::Inline);
        assert_eq!(tiled.placement, Placement::Tiled);
        let seg = std::mem::size_of::<Segment>() as u64;
        // Two more ops' clipped segments, each held with its slack.
        assert_eq!(
            tiled.bytes - inline.bytes,
            2 * inline.max_op_segments * MAX_PIECES * 2 * seg
        );
        Ok(())
    }

    #[test]
    fn a_band_never_costs_more_than_the_whole_and_the_whole_covers_the_work() -> Test {
        let r = raster();
        let size = block(1600, 384)?;
        let list = DisplayList::new(
            size,
            vec![rect_op(0, 0, 1600, 384), rect_op(100, 50, 600, 200)],
        );
        let a = admit(&list, &r, &Limits::proposed())?;
        // A band of the whole height is priced at least at the whole work.
        assert!(a.band_work(384) >= a.work);
        // More rows never cost less, and a thin band costs less than a tall one.
        let mut before = 0;
        for rows in [1, 2, 8, 32, 128, 384] {
            let w = a.band_work(rows);
            assert!(w >= before);
            before = w;
        }
        assert!(a.band_work(8) < a.band_work(384));
        // Slicing is paid for: a band always clips and sorts every segment.
        assert!(
            a.band_work(1)
                >= u64::try_from(
                    Calibration::REFERENCE
                        .nanos(0, u128::from(a.segments), 0, 0)
                        .ok_or(Refused::Overflow)?
                )?
        );
        Ok(())
    }

    #[test]
    fn banding_is_paid_for_in_the_total_and_never_below_the_whole() -> Test {
        let r = raster();
        let size = block(1600, 384)?;
        let list = DisplayList::new(
            size,
            vec![rect_op(0, 0, 1600, 384), rect_op(100, 50, 600, 200)],
        );
        let a = admit(&list, &r, &Limits::proposed())?;
        assert_eq!(a.height, 384);
        // One band of the whole height is the band's own price.
        assert_eq!(a.banded_work(384), a.band_work(384));
        assert_eq!(a.banded_work(1000), a.band_work(1000));
        // Thin bands pay the clip and sort again each time.
        assert!(a.banded_work(1) > a.banded_work(8));
        assert!(a.banded_work(8) >= a.banded_work(384));
        // 100 rows make four bands (the last one short): at most four tall ones.
        assert_eq!(a.banded_work(100), 4 * a.band_work(100));
        assert_eq!(a.banded_work(0), u64::MAX);
        // A banding can pass the ceiling the whole list passed.
        let tight = Limits {
            max_work: a.work + 1,
            ..Limits::proposed()
        };
        let b = admit(&list, &r, &tight)?;
        assert!(b.banded_work(1) > tight.max_work);
        Ok(())
    }

    #[test]
    fn the_work_meter_lets_a_producer_have_its_share_in_any_second() -> Test {
        let r = raster();
        let list = DisplayList::new(block(200, 24)?, vec![rect_op(0, 0, 50, 10)]);
        let a = admit(&list, &r, &Limits::proposed())?;
        let mut meter = WorkMeter::new(a.work * 2);
        assert_eq!(meter.take(0, &a), Ok(()));
        assert_eq!(meter.take(100, &a), Ok(()));
        // The third in the same second is over, and is not counted.
        assert_eq!(meter.take(200, &a), Err(Refused::ProducerBusy));
        assert_eq!(meter.take(300, &a), Err(Refused::ProducerBusy));
        // A second after the first, it has room for one more.
        assert_eq!(meter.take(1_001, &a), Ok(()));
        assert_eq!(meter.take(1_002, &a), Err(Refused::ProducerBusy));
        // A list worth more than a whole second can never pass.
        let mut small = WorkMeter::new(a.work - 1);
        assert_eq!(small.take(0, &a), Err(Refused::ProducerBusy));
        assert_eq!(small.take(5_000, &a), Err(Refused::ProducerBusy));
        Ok(())
    }
}
