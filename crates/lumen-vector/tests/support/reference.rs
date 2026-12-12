//! A reference for the coverage contract in `raster.rs`, used to bless the
//! golden images and never timed.
//!
//! It works differently from the rasterizers under test, which accumulate
//! signed area per cell. Here each pixel row is cut into strips at every
//! segment end and every crossing, so inside a strip no two edges cross.
//! Across a strip the winding between neighbouring edges is counted directly,
//! and each region between two edges (a trapezoid) adds its exact area to the
//! pixels it covers: to the winding area `A` weighted by its winding, and to
//! the exact inside area if the rule counts it inside.
//!
//! [`render`] draws the contract's value, the rule applied to `A`;
//! [`coverage`] gives the exact inside area, which equals it wherever windings
//! do not mix inside a pixel.
//!
//! Coordinates are 24.8 fixed point, so in pixels they are multiples of 1/256
//! below 2^21: differences and products of two of them are exact in `f64`.
//! Pixel indices are below 2^20 and clamped into the block before any
//! conversion, so the casts between them and `f64` are exact.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use lumen_vector::{FillRule, Segment, Size};

use super::run::Image;

/// One segment, top to bottom, with the direction it was drawn in.
#[derive(Clone, Copy, Debug)]
struct Edge {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    /// +1 if drawn downward (y growing), -1 if upward.
    dir: i32,
}

impl Edge {
    fn new(s: &Segment) -> Option<Edge> {
        let (ax, ay) = (s.p0.x.to_f64(), s.p0.y.to_f64());
        let (bx, by) = (s.p1.x.to_f64(), s.p1.y.to_f64());
        if ay < by {
            Some(Edge {
                x0: ax,
                y0: ay,
                x1: bx,
                y1: by,
                dir: 1,
            })
        } else if by < ay {
            Some(Edge {
                x0: bx,
                y0: by,
                x1: ax,
                y1: ay,
                dir: -1,
            })
        } else {
            // Horizontal: crosses no leftward ray, bounds no area.
            None
        }
    }

    fn x_at(&self, y: f64) -> f64 {
        self.x0 + (self.x1 - self.x0) * (y - self.y0) / (self.y1 - self.y0)
    }

    /// The x extent of the part of the edge between `top` and `bottom`.
    fn x_range(&self, top: f64, bottom: f64) -> (f64, f64) {
        let a = self.x_at(top.max(self.y0));
        let b = self.x_at(bottom.min(self.y1));
        (a.min(b), a.max(b))
    }
}

/// The y where `e` and `f` cross, if they cross at one point strictly inside
/// both.
fn crossing(e: &Edge, f: &Edge) -> Option<f64> {
    let (ex, ey) = (e.x1 - e.x0, e.y1 - e.y0);
    let (fx, fy) = (f.x1 - f.x0, f.y1 - f.y0);
    let d = ex * fy - ey * fx;
    if d == 0.0 {
        return None;
    }
    let (gx, gy) = (f.x0 - e.x0, f.y0 - e.y0);
    let t = (gx * fy - gy * fx) / d;
    let u = (gx * ey - gy * ex) / d;
    (t > 0.0 && t < 1.0 && u > 0.0 && u < 1.0).then_some(e.y0 + t * ey)
}

/// The integral over a strip of height `h` of `clamp(x(y) - c, 0, 1)`, where
/// `x` runs linearly from `xa` to `xb`: the part of column `c` left of the
/// line, times its height.
fn left_of(c: f64, xa: f64, xb: f64, h: f64) -> f64 {
    // Antiderivative of clamp(x - c, 0, 1).
    let big_f = |x: f64| {
        let u = x - c;
        if u <= 0.0 {
            0.0
        } else if u < 1.0 {
            u * u / 2.0
        } else {
            u - 0.5
        }
    };
    if (xb - xa).abs() < 1e-12 {
        h * (f64::midpoint(xa, xb) - c).clamp(0.0, 1.0)
    } else {
        h * (big_f(xb) - big_f(xa)) / (xb - xa)
    }
}

/// The exact coverage of each pixel, row-major, from 0 to 1.
#[must_use]
pub fn coverage(size: Size, segments: &[Segment], rule: FillRule) -> Vec<f64> {
    areas(size, segments, rule).0
}

/// Each pixel's area weighted by winding, `Σ w · area`, row-major: what a
/// rasterizer that accumulates signed area holds before it applies the rule.
#[must_use]
pub fn signed_area(size: Size, segments: &[Segment]) -> Vec<f64> {
    areas(size, segments, FillRule::NonZero).1
}

/// The exact inside area and the winding-weighted area of each pixel.
fn areas(size: Size, segments: &[Segment], rule: FillRule) -> (Vec<f64>, Vec<f64>) {
    let w = usize::try_from(size.width()).unwrap_or(0);
    let h = usize::try_from(size.height()).unwrap_or(0);
    let mut out = vec![0.0; w * h];
    let mut signed = vec![0.0; w * h];
    let edges: Vec<Edge> = segments.iter().filter_map(Edge::new).collect();
    let wf = f64::from(size.width());

    // Which edges reach each row.
    let mut rows: Vec<Vec<usize>> = vec![Vec::new(); h];
    for (i, e) in edges.iter().enumerate() {
        let first = e.y0.floor().max(0.0);
        let last = e.y1.ceil().min(f64::from(size.height()));
        let mut r = first;
        while r < last {
            if let Some(row) = rows.get_mut(r as usize) {
                row.push(i);
            }
            r += 1.0;
        }
    }

    let inside = |w: i32| match rule {
        FillRule::NonZero => w != 0,
        FillRule::EvenOdd => w % 2 != 0,
    };

    for (row, ids) in rows.iter().enumerate() {
        let top = row as f64;
        let bottom = top + 1.0;
        let mut es: Vec<Edge> = ids
            .iter()
            .filter_map(|&i| edges.get(i).copied())
            .filter(|e| e.y1 > top && e.y0 < bottom)
            .collect();
        if es.is_empty() {
            continue;
        }

        // Strip boundaries: the row's edges, segment ends, and crossings.
        let mut ys = vec![top, bottom];
        for e in &es {
            for y in [e.y0, e.y1] {
                if y > top && y < bottom {
                    ys.push(y);
                }
            }
        }
        es.sort_by(|a, b| {
            a.x_range(top, bottom)
                .0
                .total_cmp(&b.x_range(top, bottom).0)
        });
        let ranges: Vec<(f64, f64)> = es.iter().map(|e| e.x_range(top, bottom)).collect();
        for i in 0..es.len() {
            let (_, hi) = ranges[i];
            for j in i + 1..es.len() {
                if ranges[j].0 > hi {
                    break;
                }
                if let Some(y) = crossing(&es[i], &es[j]).filter(|&y| y > top && y < bottom) {
                    ys.push(y);
                }
            }
        }
        ys.sort_by(f64::total_cmp);
        ys.dedup();

        let line = &mut out[row * w..(row + 1) * w];
        let sline = &mut signed[row * w..(row + 1) * w];
        let mut active: Vec<(f64, f64, f64, i32)> = Vec::new();
        for strip in ys.windows(2) {
            let (ya, yb) = (strip[0], strip[1]);
            let height = yb - ya;
            if height <= 0.0 {
                continue;
            }
            let ym = f64::midpoint(ya, yb);
            active.clear();
            for e in &es {
                if e.y0 < ym && e.y1 > ym {
                    active.push((e.x_at(ym), e.x_at(ya), e.x_at(yb), e.dir));
                }
            }
            active.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut winding = 0;
            for k in 0..active.len() {
                winding += active[k].3;
                // Past the last edge the winding holds to the block's right
                // side: the clip drops edges beyond it, which cannot change
                // the winding inside.
                let (_, right_top, right_bottom, _) =
                    active.get(k + 1).copied().unwrap_or((wf, wf, wf, 0));
                if winding == 0 {
                    continue;
                }
                let counts = inside(winding);
                let (_, left_top, left_bottom, _) = active[k];
                let from = left_top.min(left_bottom).floor().max(0.0) as usize;
                let to = (right_top.max(right_bottom).ceil().max(0.0) as usize).min(w);
                for c in from..to {
                    let cf = c as f64;
                    let d = left_of(cf, right_top, right_bottom, height)
                        - left_of(cf, left_top, left_bottom, height);
                    if counts {
                        line[c] += d;
                    }
                    sline[c] += f64::from(winding) * d;
                }
            }
        }
    }
    (out, signed)
}

/// The 8-bit coverage of `a`: `round(255 · a)`, halves up, after clamping to
/// 0 ..= 1.
#[must_use]
pub fn to_u8(a: f64) -> u8 {
    (255.0 * a.clamp(0.0, 1.0) + 0.5).floor() as u8
}

/// The contract's coverage for a winding area `a`: non-zero `min(|a|, 1)`,
/// even-odd `|a|` folded into a triangle wave of period 2.
#[must_use]
pub fn apply_rule(a: f64, rule: FillRule) -> f64 {
    let a = a.abs();
    match rule {
        FillRule::NonZero => a.min(1.0),
        FillRule::EvenOdd => {
            let t = a % 2.0;
            if t > 1.0 { 2.0 - t } else { t }
        }
    }
}

/// The contract's coverage of each pixel, row-major, from 0 to 1.
#[must_use]
pub fn contract(size: Size, segments: &[Segment], rule: FillRule) -> Vec<f64> {
    signed_area(size, segments)
        .into_iter()
        .map(|a| apply_rule(a, rule))
        .collect()
}

/// The reference image for a fill: the contract's coverage in 8 bits.
#[must_use]
pub fn render(size: Size, segments: &[Segment], rule: FillRule) -> Image {
    let mut image = Image::new(size);
    for (slot, a) in image
        .coverage
        .iter_mut()
        .zip(contract(size, segments, rule))
    {
        *slot = to_u8(a);
    }
    image
}
