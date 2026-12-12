//! Curves to line segments, at a bounded tolerance and a count known in
//! advance.
//!
//! A curve is cut into `n` pieces of equal parameter step. The number `n` comes
//! from [`quad_segments`] and [`cubic_segments`], which admission calls too, so
//! the count it charges is the count drawn, by construction.
//!
//! Why the bound holds: the chord of a piece of parameter length `h` is within
//! `h² / 8 · max |B''|` of the curve. For a quadratic `B'' = 2 (p0 - 2 p1 + p2)`,
//! so `n >= sqrt(|p0 - 2 p1 + p2| / (4 tol))` pieces keep it within `tol`. For
//! a cubic `|B''| <= 6 M`, `M` the larger second difference of the control
//! points, so `n >= sqrt(3 M / (4 tol))`. The L1 norm is used for `|·|`; it is
//! never below the Euclidean one, so the count errs on the safe side. Points
//! are then rounded to 1/256 pixel, which adds at most half a unit.
//!
//! All of it is integer arithmetic: the curve is evaluated at `t = i / n` as an
//! exact rational in `i128`, then rounded once.

use crate::fixed::Fx;
use crate::geom::{Point, Segment};
use crate::list::{Path, PathEl};

/// The most pieces one curve is cut into. A curve that would need more is cut
/// into this many (and is then less accurate than the tolerance, never more
/// costly than admission charged).
///
/// Reason: every curve whose control points lie in the largest block needs at
/// most 512 pieces (quadratic) or 887 (cubic) at the finest tolerance, so no
/// curve a block can show whole is ever cut short. Only a curve reaching far
/// outside the block is, and admission still bounds the work it may cost.
pub const MAX_CURVE_SEGMENTS: u32 = 1024;

/// The finest tolerance accepted, 1/16 pixel. Finer requests use this.
pub const MIN_TOLERANCE: Fx = Fx::from_raw(16);

/// The default tolerance, a quarter of a pixel.
pub const DEFAULT_TOLERANCE: Fx = Fx::from_raw(64);

fn l1(a: Point, b: Point, c: Point) -> i64 {
    let dx = i64::from(a.x.raw()) - 2 * i64::from(b.x.raw()) + i64::from(c.x.raw());
    let dy = i64::from(a.y.raw()) - 2 * i64::from(b.y.raw()) + i64::from(c.y.raw());
    dx.abs() + dy.abs()
}

/// Smallest `n >= 1` with `n * n >= q`, capped at [`MAX_CURVE_SEGMENTS`].
fn ceil_sqrt_capped(q: u64) -> u32 {
    let cap = u64::from(MAX_CURVE_SEGMENTS);
    if q >= cap * cap {
        return MAX_CURVE_SEGMENTS;
    }
    let mut n = u64::try_from(crate::fixed::isqrt(u128::from(q))).unwrap_or(cap);
    if n * n < q {
        n += 1;
    }
    u32::try_from(n.max(1)).unwrap_or(MAX_CURVE_SEGMENTS)
}

fn tolerance_raw(tol: Fx) -> u64 {
    u64::try_from(tol.max(MIN_TOLERANCE).raw()).unwrap_or(1)
}

/// Pieces a quadratic from `p0` through `p1` to `p2` is cut into at `tol`.
#[must_use]
pub fn quad_segments(p0: Point, p1: Point, p2: Point, tol: Fx) -> u32 {
    let d = u64::try_from(l1(p0, p1, p2)).unwrap_or(u64::MAX);
    ceil_sqrt_capped(d.div_ceil(4 * tolerance_raw(tol)))
}

/// Pieces a cubic from `p0` through `p1` and `p2` to `p3` is cut into at `tol`.
#[must_use]
pub fn cubic_segments(p0: Point, p1: Point, p2: Point, p3: Point, tol: Fx) -> u32 {
    let m = l1(p0, p1, p2).max(l1(p1, p2, p3));
    let m = u64::try_from(m).unwrap_or(u64::MAX);
    ceil_sqrt_capped(m.saturating_mul(3).div_ceil(4 * tolerance_raw(tol)))
}

/// Round `num / den` to nearest (ties away from zero); `den > 0`.
fn div_round(num: i128, den: i128) -> i128 {
    if num >= 0 {
        (2 * num + den) / (2 * den)
    } else {
        -((-2 * num + den) / (2 * den))
    }
}

fn coord(v: i128) -> Fx {
    Fx::from_raw_i64(i64::try_from(v).unwrap_or(if v < 0 { i64::MIN } else { i64::MAX }))
}

/// The quadratic at `t = i / n`.
fn quad_at(p: [Point; 3], i: u32, n: u32) -> Point {
    let (i, n) = (i128::from(i), i128::from(n));
    let w = [(n - i) * (n - i), 2 * i * (n - i), i * i];
    let den = n * n;
    let mix = |f: fn(Point) -> Fx| {
        let s: i128 = p
            .iter()
            .zip(w)
            .map(|(q, w)| i128::from(f(*q).raw()) * w)
            .sum();
        coord(div_round(s, den))
    };
    Point::new(mix(|q| q.x), mix(|q| q.y))
}

/// The cubic at `t = i / n`.
fn cubic_at(p: [Point; 4], i: u32, n: u32) -> Point {
    let (i, n) = (i128::from(i), i128::from(n));
    let u = n - i;
    let w = [u * u * u, 3 * u * u * i, 3 * u * i * i, i * i * i];
    let den = n * n * n;
    let mix = |f: fn(Point) -> Fx| {
        let s: i128 = p
            .iter()
            .zip(w)
            .map(|(q, w)| i128::from(f(*q).raw()) * w)
            .sum();
        coord(div_round(s, den))
    };
    Point::new(mix(|q| q.x), mix(|q| q.y))
}

/// One step of a flattened path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flat {
    /// A subpath starts at the point.
    Begin(Point),
    /// A straight piece to the point.
    To(Point),
    /// The subpath ends; `closed` when the path closed it.
    End {
        /// The path closed the subpath with `close`.
        closed: bool,
    },
}

/// Walk `path` as straight pieces at tolerance `tol`, calling `emit` for each
/// step. Every `Begin` is followed by zero or more `To` and one `End`.
pub fn flatten(path: &Path, tol: Fx, mut emit: impl FnMut(Flat)) {
    let mut current: Option<Point> = None;
    let mut start = Point::default();
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                if current.is_some() {
                    emit(Flat::End { closed: false });
                }
                emit(Flat::Begin(p));
                start = p;
                current = Some(p);
            }
            PathEl::LineTo(p) => {
                // The path builder always begins a subpath first.
                if current.is_some() {
                    emit(Flat::To(p));
                    current = Some(p);
                }
            }
            PathEl::QuadTo(c, p) => {
                if let Some(p0) = current {
                    let n = quad_segments(p0, c, p, tol);
                    for i in 1..n {
                        emit(Flat::To(quad_at([p0, c, p], i, n)));
                    }
                    emit(Flat::To(p));
                    current = Some(p);
                }
            }
            PathEl::CubicTo(c1, c2, p) => {
                if let Some(p0) = current {
                    let n = cubic_segments(p0, c1, c2, p, tol);
                    for i in 1..n {
                        emit(Flat::To(cubic_at([p0, c1, c2, p], i, n)));
                    }
                    emit(Flat::To(p));
                    current = Some(p);
                }
            }
            PathEl::Close => {
                if current.is_some() {
                    emit(Flat::End { closed: true });
                    emit(Flat::Begin(start));
                    current = Some(start);
                }
            }
        }
    }
    if current.is_some() {
        emit(Flat::End { closed: false });
    }
}

/// Pieces flattening `path` at `tol` can give: an upper bound on the segments
/// [`flatten_fill`] appends, computed without flattening. Admission charges
/// this.
#[must_use]
pub fn fill_segment_bound(path: &Path, tol: Fx) -> u64 {
    let mut total: u64 = 0;
    let mut current: Option<Point> = None;
    // Where the open subpath started: `close` goes back there, as `flatten`
    // does, so a curve after a `close` is sized from the right point.
    let mut start: Option<Point> = None;
    for el in path.elements() {
        let pieces = match *el {
            PathEl::MoveTo(p) => {
                current = Some(p);
                start = Some(p);
                // The closing edge of the subpath this one starts.
                1
            }
            PathEl::LineTo(p) => {
                current = Some(p);
                1
            }
            PathEl::QuadTo(c, p) => {
                let n = current.map_or(0, |p0| quad_segments(p0, c, p, tol));
                current = Some(p);
                u64::from(n)
            }
            PathEl::CubicTo(c1, c2, p) => {
                let n = current.map_or(0, |p0| cubic_segments(p0, c1, c2, p, tol));
                current = Some(p);
                u64::from(n)
            }
            // Its own closing edge, and that of the subpath it starts at the
            // same point (drawn if more elements follow).
            PathEl::Close => {
                if current.is_some() {
                    current = start;
                }
                2
            }
        };
        total = total.saturating_add(pieces);
    }
    total
}

/// Flatten `path` for filling: every subpath is closed (as Canvas 2D fills
/// do), and zero-length pieces are left out. Segments are appended to `out`.
pub fn flatten_fill(path: &Path, tol: Fx, out: &mut Vec<Segment>) {
    let mut start = Point::default();
    let mut last = Point::default();
    flatten(path, tol, |step| match step {
        Flat::Begin(p) => {
            start = p;
            last = p;
        }
        Flat::To(p) => {
            if p != last {
                out.push(Segment::new(last, p));
            }
            last = p;
        }
        Flat::End { .. } => {
            if last != start {
                out.push(Segment::new(last, start));
            }
            last = start;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dist_to_quad(p: Point, q: [Point; 3]) -> f64 {
        // Dense sampling of the true curve in floats, for the test only.
        let f = |v: Fx| v.to_f64();
        (0..=4000)
            .map(|k| {
                let t = f64::from(k) / 4000.0;
                let u = 1.0 - t;
                let x = u * u * f(q[0].x) + 2.0 * u * t * f(q[1].x) + t * t * f(q[2].x);
                let y = u * u * f(q[0].y) + 2.0 * u * t * f(q[1].y) + t * t * f(q[2].y);
                ((x - f(p.x)).powi(2) + (y - f(p.y)).powi(2)).sqrt()
            })
            .fold(f64::MAX, f64::min)
    }

    #[test]
    fn a_straight_quad_is_one_piece_and_a_bent_one_more() {
        let (a, b, c) = (Point::px(0, 0), Point::px(5, 0), Point::px(10, 0));
        assert_eq!(quad_segments(a, b, c, DEFAULT_TOLERANCE), 1);
        let n = quad_segments(a, Point::px(5, 40), c, DEFAULT_TOLERANCE);
        // |d| = 80 px = 20480 units; 20480 / (4 * 64) = 80; ceil sqrt = 9.
        assert_eq!(n, 9);
    }

    #[test]
    fn every_curve_inside_the_largest_block_fits_under_the_cap_at_the_finest_tolerance() {
        let side = i32::try_from(crate::geom::MAX_SIDE_PX).unwrap_or(i32::MAX);
        let (lo, hi) = (Point::px(0, 0), Point::px(side, side));
        let (a, b) = (Point::px(side, 0), Point::px(0, side));
        // The largest second differences a block allows: 2 * side per axis.
        assert_eq!(quad_segments(lo, hi, lo, MIN_TOLERANCE), 512);
        let n = cubic_segments(lo, hi, lo, hi, MIN_TOLERANCE);
        assert_eq!(n, 887);
        assert!(n < MAX_CURVE_SEGMENTS);
        assert!(cubic_segments(a, b, a, b, MIN_TOLERANCE) <= n);
    }

    #[test]
    fn huge_curves_are_capped() {
        let n = cubic_segments(
            Point::px(-1_000_000, 0),
            Point::px(1_000_000, 1_000_000),
            Point::px(-1_000_000, -1_000_000),
            Point::px(1_000_000, 0),
            MIN_TOLERANCE,
        );
        assert_eq!(n, MAX_CURVE_SEGMENTS);
    }

    #[test]
    fn the_midpoints_of_a_flattened_quad_stay_within_tolerance() {
        let q = [Point::px(0, 0), Point::px(30, 60), Point::px(60, 0)];
        let mut path = Path::new();
        path.move_to(q[0]);
        path.quad_to(q[1], q[2]);
        let mut segs = Vec::new();
        flatten_fill(&path, DEFAULT_TOLERANCE, &mut segs);
        let tol = DEFAULT_TOLERANCE.to_f64() + 1.0 / 256.0;
        // Every piece but the closing chord.
        for s in &segs[..segs.len() - 1] {
            let mid = Point::new(
                Fx::from_raw(s.p0.x.raw().midpoint(s.p1.x.raw())),
                Fx::from_raw(s.p0.y.raw().midpoint(s.p1.y.raw())),
            );
            assert!(dist_to_quad(mid, q) <= tol, "{s:?}");
        }
    }

    #[test]
    fn the_bound_covers_what_is_flattened() {
        let mut path = Path::new();
        path.move_to(Point::px(1, 1));
        path.cubic_to(Point::px(50, -20), Point::px(-30, 80), Point::px(40, 40));
        path.quad_to(Point::px(0, 90), Point::px(3, 3));
        path.close();
        path.line_to(Point::px(7, 9));
        path.move_to(Point::px(2, 2));
        path.line_to(Point::px(2, 2));
        let mut segs = Vec::new();
        flatten_fill(&path, DEFAULT_TOLERANCE, &mut segs);
        let bound = fill_segment_bound(&path, DEFAULT_TOLERANCE);
        assert!(segs.len() as u64 <= bound, "{} > {bound}", segs.len());
        // Closed outlines: as much goes down as up.
        let net: i64 = segs
            .iter()
            .map(|s| i64::from(s.p1.y.raw()) - i64::from(s.p0.y.raw()))
            .sum();
        assert_eq!(net, 0);
    }

    #[test]
    fn a_curve_after_a_close_is_sized_from_the_subpath_start() {
        // From the last point (0, 0) the quad would look straight (1 piece);
        // `close` moves back to (0, 4000), and from there it needs 64.
        let mut path = Path::new();
        path.move_to(Point::px(0, 4000));
        path.line_to(Point::px(0, 0));
        path.close();
        path.quad_to(Point::px(1000, 0), Point::px(2000, 0));
        assert_eq!(
            quad_segments(
                Point::px(0, 4000),
                Point::px(1000, 0),
                Point::px(2000, 0),
                DEFAULT_TOLERANCE
            ),
            64
        );
        let mut segs = Vec::new();
        flatten_fill(&path, DEFAULT_TOLERANCE, &mut segs);
        let bound = fill_segment_bound(&path, DEFAULT_TOLERANCE);
        assert!(segs.len() as u64 <= bound, "{} > {bound}", segs.len());
        assert!(segs.len() > 60);
    }
}
