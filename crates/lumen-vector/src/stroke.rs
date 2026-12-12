//! Strokes, expanded into closed outlines that are filled with the non-zero
//! rule, so rasterizers only ever fill.
//!
//! The centre line is flattened at the tolerance, then every piece of it is
//! widened into a rectangle, and every corner and end gets its join or cap as
//! a convex polygon:
//!
//! - miter: the wedge out to the point where the outer edges meet, or a bevel
//!   when that point is further than the miter limit allows (the limit is a
//!   ratio to half the width, as in Canvas 2D);
//! - bevel: the triangle across the outer corner;
//! - round join and round cap: a disc of half the width, which together with
//!   the rectangles is exactly the round stroke;
//! - square cap: a half-width extension; butt cap: nothing.
//!
//! Every polygon is emitted with the same orientation, so where they overlap
//! the winding only grows and the non-zero fill is their union. The maths is
//! integer: lengths through an integer square root, directions on a 64-step
//! table of cosines in 16-bit fixed point. Zero-length pieces are skipped; a
//! subpath with no length draws nothing.

use crate::fixed::{Fx, isqrt};
use crate::flatten::{Flat, MIN_TOLERANCE, fill_segment_bound, flatten};
use crate::geom::{Point, Segment};
use crate::list::{Cap, Join, Path, PathEl, StrokeStyle};

/// Q40: the fixed point of the unit vectors below (`1 << 40` is 1).
const ONE_Q40: i64 = 1 << 40;

/// `round(2^40 * atan(2^-i))` for `i = 0..=40`, the CORDIC rotation angles.
const ATAN_Q40: [i64; 41] = [
    863_554_413_089,
    509_785_937_287,
    269_356_888_665,
    136_729_762_476,
    68_630_207_382,
    34_348_560_106,
    17_178_471_287,
    8_589_759_836,
    4_294_945_451,
    2_147_480_917,
    1_073_741_483,
    536_870_869,
    268_435_451,
    134_217_727,
    67_108_864,
    33_554_432,
    16_777_216,
    8_388_608,
    4_194_304,
    2_097_152,
    1_048_576,
    524_288,
    262_144,
    131_072,
    65_536,
    32_768,
    16_384,
    8_192,
    4_096,
    2_048,
    1_024,
    512,
    256,
    128,
    64,
    32,
    16,
    8,
    4,
    2,
    1,
];

/// `round(2^40 * K)`, the CORDIC gain correction for 41 rotations.
const CORDIC_K_Q40: i64 = 667_681_663_043;

/// `round(2^40 * pi / 2)`.
const HALF_PI_Q40: i64 = 1_727_108_826_179;

/// Most sides a disc for a round join or cap has.
///
/// Reason: with 4096 sides the gap between a disc and its polygon,
/// `r (1 - cos(pi / 4096))`, is within the finest tolerance (1/16 px) for every
/// radius up to 212,486 px (13 widths of the largest block) and within the
/// default tolerance (1/4 px) for every radius a stroke can have (half the
/// widest, 2^19 px). Fewer sides are used whenever they are enough; the count
/// is in [`stroke_segment_bound`], so admission charges it.
pub const MAX_DISC_SIDES: u32 = 4096;

/// The fewest sides a disc has.
const MIN_DISC_SIDES: u32 = 8;

/// `(cos, sin)` of `2 pi k / n` in Q40, by integer CORDIC: exact to a few
/// units in the last place, the same on every platform.
fn unit(k: u32, n: u32) -> (i64, i64) {
    let n = i128::from(n.max(1));
    // In quarter turns: 4k / n = quarter + rest / n, so the angle within the
    // quarter is exact to the last unit of Q40.
    let quarters = 4 * (i128::from(k) % n);
    let quarter = quarters / n;
    let rest = quarters % n;
    let (mut x, mut y) = (ONE_Q40, 0_i64);
    if rest != 0 {
        let mut z = i64::try_from((2 * rest * i128::from(HALF_PI_Q40) + n) / (2 * n)).unwrap_or(0);
        (x, y) = (CORDIC_K_Q40, 0);
        for (i, a) in ATAN_Q40.iter().enumerate() {
            let (dx, dy) = (y >> i, x >> i);
            if z >= 0 {
                (x, y, z) = (x - dx, y + dy, z - a);
            } else {
                (x, y, z) = (x + dx, y - dy, z + a);
            }
        }
    }
    match quarter {
        0 => (x, y),
        1 => (-y, x),
        2 => (-x, -y),
        _ => (y, -x),
    }
}

fn div_round(num: i128, den: i128) -> i64 {
    let (num, den) = if den < 0 { (-num, -den) } else { (num, den) };
    let q = if num >= 0 {
        (2 * num + den) / (2 * den)
    } else {
        -((-2 * num + den) / (2 * den))
    };
    i64::try_from(q).unwrap_or(if q < 0 { i64::MIN } else { i64::MAX })
}

/// Sides of the disc for a radius of `r` raw units at tolerance `tol`: the
/// fewest of 8, 16, 32, ... [`MAX_DISC_SIDES`] whose sagitta
/// `r (1 - cos(pi / n))` is within it.
fn disc_sides(r: i64, tol: Fx) -> u32 {
    let tol = i128::from(tol.max(MIN_TOLERANCE).raw());
    let mut n = MIN_DISC_SIDES;
    while n < MAX_DISC_SIDES {
        let (cos, _) = unit(1, 2 * n);
        if i128::from(r) * i128::from(ONE_Q40 - cos) <= tol * i128::from(ONE_Q40) {
            return n;
        }
        n *= 2;
    }
    MAX_DISC_SIDES
}

/// Segments one join of `style` adds, at most.
pub(crate) fn join_cost(style: &StrokeStyle, tol: Fx) -> u64 {
    match style.join() {
        Join::Miter => 4,
        Join::Bevel => 3,
        Join::Round => u64::from(disc_sides(i64::from(style.width().raw()) / 2, tol)),
    }
}

/// Segments one cap of `style` adds, at most.
pub(crate) fn cap_cost(style: &StrokeStyle, tol: Fx) -> u64 {
    match style.cap() {
        Cap::Butt => 0,
        Cap::Square => 4,
        Cap::Round => u64::from(disc_sides(i64::from(style.width().raw()) / 2, tol)),
    }
}

/// An upper bound on the segments [`stroke`] appends for `path`: per piece of
/// the flattened centre line a rectangle and a join, per subpath two caps.
/// Admission charges this.
#[must_use]
pub fn stroke_segment_bound(path: &Path, style: &StrokeStyle, tol: Fx) -> u64 {
    let pieces = fill_segment_bound(path, tol);
    let subpaths = path
        .elements()
        .iter()
        .filter(|e| matches!(e, PathEl::MoveTo(_) | PathEl::Close))
        .count();
    let subpaths = u64::try_from(subpaths).unwrap_or(u64::MAX);
    pieces
        .saturating_mul(4 + join_cost(style, tol))
        .saturating_add(subpaths.saturating_mul(2 * cap_cost(style, tol)))
}

/// Raw coordinates, widened.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct V {
    x: i64,
    y: i64,
}

impl V {
    fn of(p: Point) -> V {
        V {
            x: i64::from(p.x.raw()),
            y: i64::from(p.y.raw()),
        }
    }
    fn point(self) -> Point {
        Point::new(Fx::from_raw_i64(self.x), Fx::from_raw_i64(self.y))
    }
    fn plus(self, o: V) -> V {
        V {
            x: self.x + o.x,
            y: self.y + o.y,
        }
    }
    fn minus(self, o: V) -> V {
        V {
            x: self.x - o.x,
            y: self.y - o.y,
        }
    }
    fn neg(self) -> V {
        V {
            x: -self.x,
            y: -self.y,
        }
    }
}

fn cross(a: V, b: V) -> i128 {
    i128::from(a.x) * i128::from(b.y) - i128::from(a.y) * i128::from(b.x)
}

fn dot(a: V, b: V) -> i128 {
    i128::from(a.x) * i128::from(b.x) + i128::from(a.y) * i128::from(b.y)
}

/// `d` scaled by a power of two so its larger component is in
/// `[2^19, 2^20)`: exact when it grows, and within 2^-19 when it shrinks, so
/// angles keep their precision and products stay small.
fn scaled(d: V) -> V {
    let m = d.x.unsigned_abs().max(d.y.unsigned_abs());
    if m == 0 {
        return d;
    }
    let bits = 64 - m.leading_zeros();
    if bits < 20 {
        let up = 20 - bits;
        V {
            x: d.x << up,
            y: d.y << up,
        }
    } else {
        let down = bits - 20;
        V {
            x: d.x >> down,
            y: d.y >> down,
        }
    }
}

/// `|v|` rounded down.
fn length(v: V) -> i128 {
    i128::try_from(isqrt(u128::try_from(dot(v, v)).unwrap_or(0))).unwrap_or(0)
}

/// Append the closed polygon `pts`, oriented so its signed area is positive.
fn polygon(pts: &[V], out: &mut Vec<Segment>) {
    let n = pts.len();
    if n < 3 {
        return;
    }
    let area: i128 = (0..n).map(|i| cross(pts[i], pts[(i + 1) % n])).sum();
    if area == 0 {
        return;
    }
    for i in 0..n {
        let (a, b) = if area > 0 {
            (pts[i], pts[(i + 1) % n])
        } else {
            (pts[(i + 1) % n], pts[i])
        };
        if a != b {
            out.push(Segment::new(a.point(), b.point()));
        }
    }
}

struct Stroker<'a> {
    style: &'a StrokeStyle,
    /// The width in raw units; offsets are half of it.
    w: i64,
    sides: u32,
    /// The disc's unit vectors, made on first use.
    units: Vec<(i64, i64)>,
    out: &'a mut Vec<Segment>,
}

impl Stroker<'_> {
    /// The normal of `d`, half the width long, pointing to its left in maths
    /// orientation: `(-dy, dx) * w / (2 |d|)`.
    fn normal(&self, d: V) -> V {
        let len = isqrt(u128::try_from(dot(d, d)).unwrap_or(0));
        let len = i128::try_from(len).unwrap_or(i128::MAX).max(1);
        let w = i128::from(self.w);
        V {
            x: div_round(-i128::from(d.y) * w, 2 * len),
            y: div_round(i128::from(d.x) * w, 2 * len),
        }
    }

    fn disc(&mut self, c: V) {
        let r = i128::from(self.w);
        if self.units.len() != usize::try_from(self.sides).unwrap_or(0) {
            self.units = (0..self.sides).map(|k| unit(k, self.sides)).collect();
        }
        let pts: Vec<V> = self
            .units
            .iter()
            .map(|&(cos, sin)| {
                c.plus(V {
                    x: div_round(r * i128::from(cos), 2 * i128::from(ONE_Q40)),
                    y: div_round(r * i128::from(sin), 2 * i128::from(ONE_Q40)),
                })
            })
            .collect();
        polygon(&pts, self.out);
    }

    fn piece(&mut self, a: V, b: V) {
        let n = self.normal(b.minus(a));
        polygon(&[a.plus(n), b.plus(n), b.minus(n), a.minus(n)], self.out);
    }

    /// The miter tip's offset from the corner for pieces along `d0` then
    /// `d1`, on side `s`, or `None` past the miter limit.
    ///
    /// It is worked out from the directions, not from the rounded normals: at
    /// a shallow turn a normal rounded to whole raw units loses the angle. With
    /// `P = |d0| |d1|`, `D = d0.d1` and `C = d0 x d1`, the cosine between the
    /// normals gives `1 + cos = C^2 / (P (P - D))` without cancellation, the
    /// limit check `|tip| / (w / 2) <= L` is `2 P (P - D) <= L^2 C^2`, and the
    /// tip is `s (w / 2) perp(d0 |d1| + d1 |d0|) (P - D) / C^2`.
    fn miter_tip(&self, d0: V, d1: V, s: i64) -> Option<V> {
        let (a, b) = (scaled(d0), scaled(d1));
        let c = cross(a, b);
        if c == 0 {
            return None;
        }
        let (la, lb) = (length(a), length(b));
        let p = la * lb;
        let d = dot(a, b);
        let limit = i128::from(self.style.miter_limit().raw());
        let half = i128::from(self.w) * i128::from(s);
        let sum = (
            i128::from(a.x) * lb + i128::from(b.x) * la,
            i128::from(a.y) * lb + i128::from(b.y) * la,
        );
        // perp((x, y)) = (-y, x).
        if d >= 0 {
            // `P - D` cancels here, and `P` carries a rounded length. Since
            // `P^2 - D^2 = C^2`, `P - D = C^2 / (P + D)`: divide `C^2` out of
            // the limit check and the tip, and only sums are left.
            if 2 * p * 65536 > limit * limit * (p + d) {
                return None;
            }
            let den = 2 * (p + d);
            let k = |v: i128| -> Option<i64> { Some(div_round(v.checked_mul(half)?, den)) };
            return Some(V {
                x: k(-sum.1)?,
                y: k(sum.0)?,
            });
        }
        // `P - D` is a sum of two non-negative numbers. Both sides are
        // non-negative; a right side too big for an i128 is far past any left
        // side (below 2^99).
        let pd = p - d;
        let left = 2 * p * pd * 65536;
        let right = (limit * limit).checked_mul(c * c);
        if right.is_some_and(|r| left > r) {
            return None;
        }
        let den = 2 * c * c;
        // pd / den < 2^42 / 2 for the scaled vectors.
        let k = |v: i128| -> Option<i64> {
            let num = v.checked_mul(pd)?.checked_mul(half)?;
            Some(div_round(num, den))
        };
        Some(V {
            x: k(-sum.1)?,
            y: k(sum.0)?,
        })
    }

    fn join(&mut self, p: V, d0: V, d1: V) {
        let turn = cross(d0, d1);
        if turn == 0 && dot(d0, d1) > 0 {
            return;
        }
        // The outer side is away from the turn.
        let s = if turn > 0 { -1 } else { 1 };
        let (n0, n1) = (self.normal(d0), self.normal(d1));
        let (o0, o1) = if s > 0 {
            (n0, n1)
        } else {
            (n0.neg(), n1.neg())
        };
        match self.style.join() {
            Join::Round => self.disc(p),
            Join::Bevel => polygon(&[p, p.plus(o0), p.plus(o1)], self.out),
            Join::Miter => {
                if let Some(tip) = self.miter_tip(d0, d1, s) {
                    polygon(&[p, p.plus(o0), p.plus(tip), p.plus(o1)], self.out);
                } else {
                    polygon(&[p, p.plus(o0), p.plus(o1)], self.out);
                }
            }
        }
    }

    fn cap(&mut self, end: V, d: V) {
        match self.style.cap() {
            Cap::Butt => {}
            Cap::Round => self.disc(end),
            Cap::Square => {
                let n = self.normal(d);
                // The direction, half the width long: n turned back by 90 degrees.
                let t = V { x: n.y, y: -n.x };
                polygon(
                    &[
                        end.plus(n),
                        end.plus(n).plus(t),
                        end.minus(n).plus(t),
                        end.minus(n),
                    ],
                    self.out,
                );
            }
        }
    }

    fn subpath(&mut self, pts: &[V], closed: bool) {
        if pts.len() < 2 {
            return;
        }
        for pair in pts.windows(2) {
            self.piece(pair[0], pair[1]);
        }
        for i in 1..pts.len() - 1 {
            self.join(pts[i], pts[i].minus(pts[i - 1]), pts[i + 1].minus(pts[i]));
        }
        let last = pts.len() - 1;
        if closed {
            if pts[last] != pts[0] {
                self.piece(pts[last], pts[0]);
                self.join(
                    pts[last],
                    pts[last].minus(pts[last - 1]),
                    pts[0].minus(pts[last]),
                );
                self.join(pts[0], pts[0].minus(pts[last]), pts[1].minus(pts[0]));
            } else if pts.len() > 2 {
                self.join(pts[0], pts[0].minus(pts[last - 1]), pts[1].minus(pts[0]));
            }
        } else {
            self.cap(pts[0], pts[0].minus(pts[1]));
            self.cap(pts[last], pts[last].minus(pts[last - 1]));
        }
    }
}

/// Expand the stroke of `path` with `style` at tolerance `tol` into closed
/// outlines, appended to `out`, to be filled with the non-zero rule.
pub fn stroke(path: &Path, style: &StrokeStyle, tol: Fx, out: &mut Vec<Segment>) {
    let w = i64::from(style.width().raw());
    let mut s = Stroker {
        style,
        w,
        sides: disc_sides(w / 2, tol),
        units: Vec::new(),
        out,
    };
    let mut pts: Vec<V> = Vec::new();
    flatten(path, tol, |step| match step {
        Flat::Begin(p) => {
            pts.clear();
            pts.push(V::of(p));
        }
        Flat::To(p) => {
            let v = V::of(p);
            if pts.last() != Some(&v) {
                pts.push(v);
            }
        }
        Flat::End { closed } => {
            s.subpath(&pts, closed);
            pts.clear();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixed::LIMIT_PX;
    use crate::list::ListError;

    fn style(w: i32, join: Join, cap: Cap) -> Result<StrokeStyle, ListError> {
        StrokeStyle::new(Fx::from_px(w), join, Fx::from_px(10), cap)
    }

    /// Winding number at `(x, y)` pixels plus a half, by crossings.
    fn winding(segs: &[Segment], x: f64, y: f64) -> i32 {
        segs.iter()
            .map(|s| {
                let (x0, y0, x1, y1) = (
                    s.p0.x.to_f64(),
                    s.p0.y.to_f64(),
                    s.p1.x.to_f64(),
                    s.p1.y.to_f64(),
                );
                if (y0 <= y) != (y1 <= y) {
                    let xc = x0 + (y - y0) * (x1 - x0) / (y1 - y0);
                    if xc < x {
                        return if y1 > y0 { 1 } else { -1 };
                    }
                }
                0
            })
            .sum()
    }

    fn line(a: Point, b: Point) -> Path {
        let mut p = Path::new();
        p.move_to(a);
        p.line_to(b);
        p
    }

    #[test]
    #[allow(clippy::cast_precision_loss)]
    fn the_unit_vectors_match_the_true_angles() {
        let one = ONE_Q40 as f64;
        for n in [8, 12, 64, 1000, 4096, 8192] {
            for k in (0..n).step_by(usize::try_from(n / 64).unwrap_or(1).max(1)) {
                let (c, s) = unit(k, n);
                let a = 2.0 * std::f64::consts::PI * f64::from(k) / f64::from(n);
                // Within 2^-36 of the true value: under 1/256 of a raw unit on
                // the largest radius (2^27 raw units).
                assert!(
                    (c as f64 / one - a.cos()).abs() < 2f64.powi(-36),
                    "{k}/{n} cos"
                );
                assert!(
                    (s as f64 / one - a.sin()).abs() < 2f64.powi(-36),
                    "{k}/{n} sin"
                );
            }
        }
        assert_eq!(unit(0, 4), (ONE_Q40, 0));
        assert_eq!(unit(2, 4), (-ONE_Q40, 0));
    }

    #[test]
    #[allow(clippy::cast_precision_loss)]
    fn each_disc_size_is_the_fewest_within_tolerance_and_the_cap_covers_the_widest_stroke() {
        let sagitta =
            |r_raw: i64, n: u32| r_raw as f64 * (1.0 - (std::f64::consts::PI / f64::from(n)).cos());
        for r_px in [1, 3, 10, 52, 53, 200, 1000, 13_000, 60_000, 212_000] {
            let r = i64::from(r_px) * 256;
            let n = disc_sides(r, MIN_TOLERANCE);
            assert!(sagitta(r, n) <= 16.0, "{r_px} px: {n} sides too few");
            if n > MIN_DISC_SIDES {
                assert!(
                    sagitta(r, n / 2) > 16.0,
                    "{r_px} px: {n} sides more than needed"
                );
            }
        }
        // Half the widest stroke, at the default tolerance.
        let widest = i64::from(Fx::MAX.raw()) / 2;
        assert!(disc_sides(widest, crate::flatten::DEFAULT_TOLERANCE) <= MAX_DISC_SIDES);
        assert!(sagitta(widest, MAX_DISC_SIDES) <= 64.0);
    }

    #[test]
    fn a_butt_line_covers_its_width_and_not_its_ends() -> Result<(), ListError> {
        let mut segs = Vec::new();
        stroke(
            &line(Point::px(10, 10), Point::px(30, 10)),
            &style(4, Join::Miter, Cap::Butt)?,
            Fx::from_raw(64),
            &mut segs,
        );
        assert_ne!(winding(&segs, 20.0, 11.5), 0);
        assert_ne!(winding(&segs, 20.0, 8.5), 0);
        assert_eq!(winding(&segs, 20.0, 12.5), 0);
        assert_eq!(winding(&segs, 9.0, 10.0), 0);
        assert_eq!(winding(&segs, 31.0, 10.0), 0);
        Ok(())
    }

    #[test]
    fn square_and_round_caps_reach_past_the_ends() -> Result<(), ListError> {
        for cap in [Cap::Square, Cap::Round] {
            let mut segs = Vec::new();
            stroke(
                &line(Point::px(10, 10), Point::px(30, 10)),
                &style(4, Join::Miter, cap)?,
                Fx::from_raw(64),
                &mut segs,
            );
            assert_ne!(winding(&segs, 9.0, 10.0), 0, "{cap:?}");
            assert_ne!(winding(&segs, 31.5, 10.2), 0, "{cap:?}");
            assert_eq!(winding(&segs, 32.5, 10.0), 0, "{cap:?}");
        }
        Ok(())
    }

    #[test]
    fn a_right_angle_miter_fills_the_corner_and_a_bevel_cuts_it() -> Result<(), ListError> {
        let mut path = line(Point::px(10, 30), Point::px(10, 10));
        path.line_to(Point::px(30, 10));
        for (join, corner) in [
            (Join::Miter, true),
            (Join::Bevel, false),
            (Join::Round, false),
        ] {
            let mut segs = Vec::new();
            stroke(
                &path,
                &style(8, join, Cap::Butt)?,
                Fx::from_raw(64),
                &mut segs,
            );
            // The outer corner at (6, 6): inside a miter only.
            assert_eq!(winding(&segs, 6.5, 6.5) != 0, corner, "{join:?}");
            // The inside of the stroke near the corner is always covered.
            assert_ne!(winding(&segs, 12.0, 12.0), 0, "{join:?}");
            // Windings never cancel: both rectangles cover (11, 11), and as
            // every polygon is the same way round they add up.
            assert!(winding(&segs, 11.0, 11.0).abs() >= 2, "{join:?}");
        }
        Ok(())
    }

    #[test]
    fn a_sharp_miter_past_the_limit_becomes_a_bevel() -> Result<(), ListError> {
        let mut path = line(Point::px(0, 0), Point::px(50, 2));
        path.line_to(Point::px(0, 4));
        let mut segs = Vec::new();
        stroke(
            &path,
            &StrokeStyle::new(Fx::from_px(4), Join::Miter, Fx::from_px(2), Cap::Butt)?,
            Fx::from_raw(64),
            &mut segs,
        );
        assert_eq!(winding(&segs, 60.0, 2.0), 0);
        Ok(())
    }

    #[test]
    fn the_bound_covers_every_stroke() -> Result<(), ListError> {
        let mut path = Path::new();
        path.move_to(Point::px(5, 5));
        path.cubic_to(Point::px(60, -10), Point::px(-20, 70), Point::px(40, 40));
        path.line_to(Point::px(40, 40));
        path.line_to(Point::px(5, 40));
        path.close();
        path.move_to(Point::px(1, 1));
        path.line_to(Point::px(9, 1));
        for join in [Join::Miter, Join::Bevel, Join::Round] {
            for cap in [Cap::Butt, Cap::Square, Cap::Round] {
                let st = style(12, join, cap)?;
                let mut segs = Vec::new();
                stroke(&path, &st, Fx::from_raw(64), &mut segs);
                let bound = stroke_segment_bound(&path, &st, Fx::from_raw(64));
                assert!(
                    segs.len() as u64 <= bound,
                    "{join:?} {cap:?}: {} > {bound}",
                    segs.len()
                );
                let net: i64 = segs
                    .iter()
                    .map(|s| i64::from(s.p1.y.raw()) - i64::from(s.p0.y.raw()))
                    .sum();
                assert_eq!(net, 0, "outlines are closed");
            }
        }
        Ok(())
    }

    #[test]
    fn the_widest_stroke_and_largest_miter_limit_stay_bounded_and_closed() -> Result<(), ListError>
    {
        // Sharp turns near the edge of the coordinate range.
        let far = LIMIT_PX - 1;
        let mut path = Path::new();
        path.move_to(Point::px(-far, -far));
        path.line_to(Point::px(far, -far + 1));
        path.line_to(Point::px(-far, -far + 2));
        path.quad_to(Point::px(far, far), Point::px(0, far));
        path.move_to(Point::px(10, 10));
        path.line_to(Point::px(20, 10));
        path.line_to(Point::px(10, 11));
        for join in [Join::Miter, Join::Bevel, Join::Round] {
            for cap in [Cap::Butt, Cap::Square, Cap::Round] {
                let st = StrokeStyle::new(Fx::MAX, join, Fx::MAX, cap)?;
                for tol in [MIN_TOLERANCE, crate::flatten::DEFAULT_TOLERANCE] {
                    let mut segs = Vec::new();
                    stroke(&path, &st, tol, &mut segs);
                    let bound = stroke_segment_bound(&path, &st, tol);
                    assert!(segs.len() as u64 <= bound, "{join:?} {cap:?}");
                    let net: i64 = segs
                        .iter()
                        .map(|s| i64::from(s.p1.y.raw()) - i64::from(s.p0.y.raw()))
                        .sum();
                    assert_eq!(net, 0, "{join:?} {cap:?}: outlines are closed");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn a_curve_after_a_close_is_in_the_stroke_bound() -> Result<(), ListError> {
        let mut path = Path::new();
        path.move_to(Point::px(0, 4000));
        path.line_to(Point::px(0, 0));
        path.close();
        path.quad_to(Point::px(1000, 0), Point::px(2000, 0));
        for join in [Join::Miter, Join::Bevel, Join::Round] {
            for cap in [Cap::Butt, Cap::Square, Cap::Round] {
                let st = style(12, join, cap)?;
                let mut segs = Vec::new();
                stroke(&path, &st, Fx::from_raw(64), &mut segs);
                let bound = stroke_segment_bound(&path, &st, Fx::from_raw(64));
                assert!(
                    segs.len() as u64 <= bound,
                    "{join:?} {cap:?}: {} > {bound}",
                    segs.len()
                );
                assert!(
                    segs.len() > 60 * 4,
                    "{join:?} {cap:?}: the curve is stroked"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn a_stroke_wider_than_the_old_cap_draws_its_full_width() -> Result<(), ListError> {
        // 1000 px wide: the old cap was 256.
        let mut segs = Vec::new();
        stroke(
            &line(Point::px(0, 0), Point::px(100, 0)),
            &style(1000, Join::Miter, Cap::Butt)?,
            Fx::from_raw(64),
            &mut segs,
        );
        assert_ne!(winding(&segs, 50.0, 499.0), 0);
        assert_ne!(winding(&segs, 50.0, -500.0), 0);
        assert_eq!(winding(&segs, 50.0, 501.0), 0);
        Ok(())
    }

    #[test]
    fn a_miter_limit_above_the_old_cap_keeps_a_long_miter() -> Result<(), ListError> {
        // A turn of about 1 degree: the miter ratio is 117.7, so a limit of
        // 200 keeps the miter and the old cap of 64 would have cut it to a
        // bevel. The tip is at about (1117.7, -1).
        let mut path = Path::new();
        path.move_to(Point::px(0, 0));
        path.line_to(Point::px(1000, 0));
        path.line_to(Point::px(0, 17));
        let st = StrokeStyle::new(Fx::from_px(2), Join::Miter, Fx::from_px(200), Cap::Butt)?;
        let mut segs = Vec::new();
        stroke(&path, &st, Fx::from_raw(64), &mut segs);
        assert_ne!(winding(&segs, 1058.0, -0.5), 0);
        let capped = StrokeStyle::new(Fx::from_px(2), Join::Miter, Fx::from_px(64), Cap::Butt)?;
        let mut segs = Vec::new();
        stroke(&path, &capped, Fx::from_raw(64), &mut segs);
        assert_eq!(winding(&segs, 1058.0, -0.5), 0);
        Ok(())
    }

    #[test]
    #[allow(clippy::cast_precision_loss)]
    fn a_miter_tip_never_passes_the_limit_times_half_the_width() -> Result<(), ListError> {
        let limits = [
            Fx::ONE,
            Fx::from_raw(384),
            Fx::from_px(4),
            Fx::from_px(10),
            Fx::from_px(64),
            Fx::from_px(200),
            Fx::MAX,
        ];
        // Turns from about 0.06 degrees to 180, both ways round.
        let second = [
            (1, 1000),
            (17, 1000),
            (100, 1000),
            (1000, 1000),
            (1000, 1),
            (1000, -1),
            (3, -2),
            (-7, 1),
        ];
        let mut out = Vec::new();
        for w in 1..=8_i64 {
            for limit in limits {
                let st = StrokeStyle::new(Fx::from_raw_i64(w), Join::Miter, limit, Cap::Butt)?;
                let stroker = Stroker {
                    style: &st,
                    w,
                    sides: MIN_DISC_SIDES,
                    units: Vec::new(),
                    out: &mut out,
                };
                for (sy, sx) in second {
                    for sign in [1, -1] {
                        let d0 = V { x: 1000, y: 0 };
                        let d1 = V {
                            x: -sx,
                            y: sign * sy,
                        };
                        let side = if cross(d0, d1) > 0 { -1 } else { 1 };
                        let l = limit.to_f64();
                        // The true ratio |tip| / (w / 2) is 1 / sin(theta / 2),
                        // theta the angle between the pieces: sqrt(2 / (1 + cos)),
                        // cos between the two directions.
                        let (a, b) = ((d0.x as f64, d0.y as f64), (d1.x as f64, d1.y as f64));
                        let cos_turn = (a.0 * b.0 + a.1 * b.1) / (a.0.hypot(a.1) * b.0.hypot(b.1));
                        let ratio = (2.0 / (1.0 + cos_turn)).sqrt();
                        match stroker.miter_tip(d0, d1, side) {
                            Some(tip) => {
                                let len = (tip.x as f64).hypot(tip.y as f64);
                                // One raw unit for rounding the tip.
                                assert!(
                                    len <= l * w as f64 / 2.0 + 1.0,
                                    "w {w} L {l} ({sx}, {sy}): {len}"
                                );
                                assert!(
                                    ratio <= l * 1.0001,
                                    "w {w} L {l} ({sx}, {sy}): kept at ratio {ratio}"
                                );
                            }
                            None => assert!(
                                ratio >= l * 0.9999,
                                "w {w} L {l} ({sx}, {sy}): cut at ratio {ratio}"
                            ),
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Shallow turns, where `P - D` cancels: the tip must stay within the limit.
    #[test]
    #[allow(clippy::cast_precision_loss)]
    fn a_shallow_miter_never_sticks_out_past_the_limit() -> Result<(), ListError> {
        let mut out = Vec::new();
        let mut seed = 12345_u64;
        let mut next = move |m: i64| -> i64 {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            i64::try_from(seed >> 33).unwrap_or(0) % m
        };
        let mut cases = vec![(
            V {
                x: 209_780,
                y: 1174,
            },
            V {
                x: 209_783,
                y: 1189,
            },
        )];
        for _ in 0..4000 {
            let x = 20_000 + next(1_000_000);
            let y0 = next(2000) - 1000;
            let y1 = y0 + next(40) - 20;
            cases.push((
                V { x, y: y0 },
                V {
                    x: x + next(10),
                    y: y1,
                },
            ));
        }
        for (d0, d1) in cases {
            if cross(d0, d1) == 0 {
                continue;
            }
            for (w, limit) in [
                (65_536, Fx::from_px(4)),
                (256, Fx::from_raw(512)),
                (4000, Fx::from_px(2)),
            ] {
                let st = StrokeStyle::new(Fx::from_raw_i64(w), Join::Miter, limit, Cap::Butt)?;
                let stroker = Stroker {
                    style: &st,
                    w,
                    sides: MIN_DISC_SIDES,
                    units: Vec::new(),
                    out: &mut out,
                };
                let side = if cross(d0, d1) > 0 { -1 } else { 1 };
                let (a, b) = ((d0.x as f64, d0.y as f64), (d1.x as f64, d1.y as f64));
                let cos_turn = (a.0 * b.0 + a.1 * b.1) / (a.0.hypot(a.1) * b.0.hypot(b.1));
                let ratio = (2.0 / (1.0 + cos_turn)).sqrt();
                let l = limit.to_f64();
                if let Some(tip) = stroker.miter_tip(d0, d1, side) {
                    let len = (tip.x as f64).hypot(tip.y as f64);
                    assert!(
                        len <= l * w as f64 / 2.0 + 1.0,
                        "{d0:?} {d1:?} w {w}: {len}"
                    );
                    let n0 = stroker.normal(d0);
                    let n = if side > 0 { n0 } else { n0.neg() };
                    assert!(
                        dot(tip, n) > 0,
                        "{d0:?} {d1:?} w {w}: tip on the wrong side"
                    );
                } else {
                    assert!(
                        ratio >= l * 0.9999,
                        "{d0:?} {d1:?} w {w}: cut at ratio {ratio}"
                    );
                }
            }
        }
        Ok(())
    }
}
