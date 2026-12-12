//! The always-on block clip, done once in shared code so every rasterizer gets
//! the same, in-bounds input.
//!
//! [`clip`] guarantees for every segment it emits:
//!
//! - `0 <= x <= width` and `0 <= y <= height` at both ends (in [`Fx`]);
//! - it is not level (`p0.y != p1.y`): level segments add no winding;
//! - its direction, and so its winding, is that of the input.
//!
//! Parts above or below the block are dropped. Parts left of it are moved onto
//! `x = 0` as vertical segments, which keeps the winding of every pixel inside.
//! Parts right of it are dropped: no pixel lies to their right. One input
//! segment gives at most [`MAX_PIECES`] outputs.

use crate::fixed::Fx;
use crate::geom::{Point, Segment, Size};

/// Most segments [`clip`] makes from one input segment.
pub const MAX_PIECES: u64 = 2;

fn div_round(num: i128, den: i128) -> i128 {
    let (num, den) = if den < 0 { (-num, -den) } else { (num, den) };
    if num >= 0 {
        (2 * num + den) / (2 * den)
    } else {
        -((-2 * num + den) / (2 * den))
    }
}

/// `a + (b - a) * (v - va) / (vb - va)`, rounded; `va != vb`.
fn lerp(a: i64, b: i64, v: i64, va: i64, vb: i64) -> i64 {
    let t = div_round(i128::from(b - a) * i128::from(v - va), i128::from(vb - va));
    let r = i128::from(a) + t;
    i64::try_from(r).unwrap_or(if r < 0 { i64::MIN } else { i64::MAX })
}

fn fx(v: i64) -> Fx {
    Fx::from_raw_i64(v)
}

/// Clip `segments` to the block of `size`, appending the pieces to `out`.
pub fn clip(size: Size, segments: &[Segment], out: &mut Vec<Segment>) {
    let w = i64::from(size.right().raw());
    let h = i64::from(size.bottom().raw());
    for s in segments {
        let (mut ax, mut ay) = (i64::from(s.p0.x.raw()), i64::from(s.p0.y.raw()));
        let (mut bx, mut by) = (i64::from(s.p1.x.raw()), i64::from(s.p1.y.raw()));
        if ay == by || ay.max(by) <= 0 || ay.min(by) >= h {
            continue;
        }
        // Clip to 0 <= y <= h along the segment, keeping its direction.
        let (x0, y0, x1, y1) = (ax, ay, bx, by);
        for y_edge in [0, h] {
            if (ay - y_edge) * (by - y_edge) < 0 {
                let x = lerp(x0, x1, y_edge, y0, y1);
                let outside_a = if y_edge == 0 { ay < 0 } else { ay > h };
                if outside_a {
                    (ax, ay) = (x, y_edge);
                } else {
                    (bx, by) = (x, y_edge);
                }
            }
        }
        ay = ay.clamp(0, h);
        by = by.clamp(0, h);
        if ay == by {
            continue;
        }
        // Cut where it crosses x = 0 and x = w, in order along the segment.
        let mut points = [(ax, ay); 4];
        let mut n = 1;
        let mut cuts = [(0_i64, 0_i64); 2];
        let mut k = 0;
        for x_edge in [0, w] {
            if (ax - x_edge) * (bx - x_edge) < 0 {
                cuts[k] = (x_edge, lerp(ay, by, x_edge, ax, bx));
                k += 1;
            }
        }
        if k == 2 && (cuts[0].1 - ay).abs() > (cuts[1].1 - ay).abs() {
            cuts.swap(0, 1);
        }
        for c in &cuts[..k] {
            points[n] = *c;
            n += 1;
        }
        points[n] = (bx, by);
        n += 1;
        for pair in points[..n].windows(2) {
            let ((px, py), (qx, qy)) = (pair[0], pair[1]);
            if py == qy {
                continue;
            }
            let mid2 = px + qx;
            let (px, qx) = if mid2 < 0 {
                (0, 0)
            } else if mid2 > 2 * w {
                continue;
            } else {
                (px.clamp(0, w), qx.clamp(0, w))
            };
            out.push(Segment::new(
                Point::new(fx(px), fx(py)),
                Point::new(fx(qx), fx(qy)),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::BadSize;

    type R = Result<(), BadSize>;

    fn seg(x0: i32, y0: i32, x1: i32, y1: i32) -> Segment {
        Segment::new(Point::px(x0, y0), Point::px(x1, y1))
    }

    fn clip_one(s: Segment) -> Result<Vec<Segment>, BadSize> {
        let mut out = Vec::new();
        clip(Size::new(10, 10)?, &[s], &mut out);
        Ok(out)
    }

    #[test]
    fn inside_segments_pass_unchanged_and_level_ones_vanish() -> R {
        assert_eq!(clip_one(seg(1, 1, 5, 8))?, vec![seg(1, 1, 5, 8)]);
        assert_eq!(clip_one(seg(1, 4, 9, 4))?, Vec::<Segment>::new());
        assert_eq!(clip_one(seg(1, -5, 9, -1))?, Vec::<Segment>::new());
        assert_eq!(clip_one(seg(1, 11, 9, 20))?, Vec::<Segment>::new());
        Ok(())
    }

    #[test]
    fn rows_outside_are_cut_off_keeping_the_direction() -> R {
        assert_eq!(clip_one(seg(5, -10, 5, 20))?, vec![seg(5, 0, 5, 10)]);
        assert_eq!(clip_one(seg(5, 20, 5, -10))?, vec![seg(5, 10, 5, 0)]);
        Ok(())
    }

    #[test]
    fn left_parts_move_onto_the_edge_and_right_parts_drop() -> R {
        assert_eq!(
            clip_one(seg(-6, 0, 4, 10))?,
            vec![seg(0, 0, 0, 6), seg(0, 6, 4, 10)]
        );
        assert_eq!(clip_one(seg(-6, 0, -1, 10))?, vec![seg(0, 0, 0, 10)]);
        assert_eq!(clip_one(seg(12, 0, 15, 10))?, Vec::<Segment>::new());
        assert_eq!(clip_one(seg(5, 0, 15, 10))?, vec![seg(5, 0, 10, 5)]);
        Ok(())
    }

    #[test]
    fn a_segment_across_both_sides_gives_two_pieces() -> R {
        let out = clip_one(seg(-10, 0, 20, 10))?;
        assert_eq!(out.len(), 2);
        assert!(out.len() as u64 <= MAX_PIECES);
        assert_eq!(out[0].p0, Point::px(0, 0));
        assert_eq!(out[1].p1.x, Fx::from_px(10));
        Ok(())
    }

    #[test]
    fn extreme_coordinates_stay_inside() -> R {
        let big = Segment::new(Point::new(Fx::MIN, Fx::MIN), Point::new(Fx::MAX, Fx::MAX));
        let ten = Fx::from_px(10);
        for s in clip_one(big)? {
            for p in [s.p0, s.p1] {
                assert!(
                    p.x >= Fx::ZERO && p.x <= ten && p.y >= Fx::ZERO && p.y <= ten,
                    "{s:?}"
                );
            }
        }
        Ok(())
    }
}
