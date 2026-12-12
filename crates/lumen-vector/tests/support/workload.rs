//! The reference workload corpus: whole display lists of the kinds of
//! drawing a producer will really send, at realistic sizes. Limits are sized
//! against this, so each workload is deliberately large; the biggest of each
//! kind is what a cap has to let through with headroom.
//!
//! Everything is generated from fixed seeds and the sine and cosine below,
//! which use only `+ - * /` (exactly rounded the same way everywhere), not
//! the platform's own functions, so the corpus is the same on every machine.
//! `tests/harness.rs` pins each workload's shape and a hash of its contents.
//! Nothing here parses a string.

use lumen_vector::list::{Angle, TURN};
use lumen_vector::{
    Cap, DisplayList, FillRule, Fx, Join, Op, Paint, Path, Point, Rgba8, Size, StrokeStyle,
};

use super::corpus::Lcg;

/// One named display list.
#[derive(Clone, Debug)]
pub struct Workload {
    /// A stable name for reports.
    pub name: &'static str,
    /// What it stands for.
    pub what: &'static str,
    /// The drawing.
    pub list: DisplayList,
}

/// Sine by a Taylor series on `[-pi, pi]`, within 1e-12. Only basic
/// arithmetic, so the result is identical on every platform.
pub fn sin(x: f64) -> f64 {
    let tau = std::f64::consts::TAU;
    let x = x - (x / tau).round() * tau;
    let x2 = x * x;
    let (mut term, mut sum) = (x, x);
    for k in 1..=12_u32 {
        term = -term * x2 / f64::from((2 * k) * (2 * k + 1));
        sum += term;
    }
    sum
}

/// Cosine, as the sine a quarter turn on.
pub fn cos(x: f64) -> f64 {
    sin(x + std::f64::consts::FRAC_PI_2)
}

/// A point from float pixels, saturating into the fixed-point range.
fn pt(x: f64, y: f64) -> Point {
    let fx = |v: f64| Fx::from_f64(v.clamp(-1_000_000.0, 1_000_000.0)).unwrap_or(Fx::ZERO);
    Point::new(fx(x), fx(y))
}

fn px(v: f64) -> Fx {
    Fx::from_f64(v).unwrap_or(Fx::ZERO)
}

fn solid(r: u8, g: u8, b: u8, a: u8) -> Paint {
    Paint::Solid(Rgba8::new(r, g, b, a))
}

fn style(width: f64, join: Join, cap: Cap, miter: f64) -> StrokeStyle {
    // Every corpus style is inside the allowed ranges.
    StrokeStyle::new(px(width), join, px(miter), cap).expect("corpus stroke style is valid")
}

fn size(w: u32, h: u32) -> Size {
    Size::new(w, h).expect("corpus block size is valid")
}

fn palette(i: usize) -> Paint {
    const C: [(u8, u8, u8); 8] = [
        (31, 119, 180),
        (255, 127, 14),
        (44, 160, 44),
        (214, 39, 40),
        (148, 103, 189),
        (140, 86, 75),
        (227, 119, 194),
        (23, 190, 207),
    ];
    let (r, g, b) = C[i % C.len()];
    solid(r, g, b, 255)
}

fn fill(path: Path, rule: FillRule, paint: Paint) -> Op {
    Op::Fill { path, rule, paint }
}

fn stroke(path: Path, style: StrokeStyle, paint: Paint) -> Op {
    Op::Stroke { path, style, paint }
}

/// A noisy series of `n` points across `w`, around `mid`, as a polyline.
fn series(rng: &mut Lcg, n: u32, w: f64, mid: f64, amp: f64) -> Vec<(f64, f64)> {
    let mut y = mid;
    (0..n)
        .map(|i| {
            let step = f64::from(rng.below(2001)) / 1000.0 - 1.0;
            y = (y + step * amp * 0.08).clamp(mid - amp, mid + amp);
            (f64::from(i) * w / f64::from(n.max(1) - 1).max(1.0), y)
        })
        .collect()
}

fn polyline(points: &[(f64, f64)]) -> Path {
    let mut p = Path::new();
    for (k, (x, y)) in points.iter().enumerate() {
        if k == 0 {
            p.move_to(pt(*x, *y));
        } else {
            p.line_to(pt(*x, *y));
        }
    }
    p
}

/// A dense multi-series line chart: gridlines, `n_series` polylines of
/// `points` points each, and two filled areas.
fn series_chart(n_series: u32, points: u32, areas: u32, seed: u64) -> DisplayList {
    let (w, h) = (1600.0, 384.0);
    let mut rng = Lcg::new(seed);
    let mut ops = Vec::new();
    let mut grid = Path::new();
    for k in 0..=24 {
        let y = f64::from(k) * h / 24.0;
        grid.move_to(pt(0.0, y));
        grid.line_to(pt(w, y));
    }
    for k in 0..=40 {
        let x = f64::from(k) * w / 40.0;
        grid.move_to(pt(x, 0.0));
        grid.line_to(pt(x, h));
    }
    ops.push(stroke(
        grid,
        style(1.0, Join::Miter, Cap::Butt, 10.0),
        solid(60, 60, 60, 255),
    ));
    for a in 0..areas {
        let s = series(&mut rng, points, w, h * 0.6, h * 0.25);
        let mut p = polyline(&s);
        p.line_to(pt(w, h));
        p.line_to(pt(0.0, h));
        p.close();
        ops.push(fill(
            p,
            FillRule::NonZero,
            solid(31, 119, 180, 60 + 10 * u8::try_from(a).unwrap_or(0)),
        ));
    }
    for k in 0..n_series {
        let s = series(&mut rng, points, w, h / 2.0, h * 0.4);
        ops.push(stroke(
            polyline(&s),
            style(1.5, Join::Round, Cap::Round, 10.0),
            palette(k as usize),
        ));
    }
    DisplayList::new(size(1600, 384), ops)
}

/// Thousands of small filled dots (a scatter plot).
fn scatter(n: u32) -> DisplayList {
    let mut rng = Lcg::new(0x5CA7);
    let mut ops = Vec::new();
    for group in 0..8 {
        let mut p = Path::new();
        for _ in 0..n / 8 {
            let c = pt(f64::from(rng.below(1600)), f64::from(rng.below(384)));
            p.arc(
                c,
                Fx::from_px(2 + i32::try_from(rng.below(3)).unwrap_or(0)),
                Angle::from_units(0),
                Angle::from_units(TURN),
                false,
            );
            p.close();
        }
        ops.push(fill(p, FillRule::NonZero, palette(group)));
    }
    DisplayList::new(size(1600, 384), ops)
}

/// A node and edge diagram: boxes with outlines and a dot, curved edges, and
/// arrowheads.
fn diagram(nodes: u32, edges: u32) -> DisplayList {
    let mut rng = Lcg::new(0xD1A6);
    let centres: Vec<(f64, f64)> = (0..nodes)
        .map(|_| {
            (
                40.0 + f64::from(rng.below(1840)),
                30.0 + f64::from(rng.below(1020)),
            )
        })
        .collect();
    let mut ops = Vec::new();
    let mut edge_path = Path::new();
    let mut heads = Path::new();
    for _ in 0..edges {
        let a = centres[rng.below(nodes) as usize];
        let b = centres[rng.below(nodes) as usize];
        let dx = b.0 - a.0;
        edge_path.move_to(pt(a.0, a.1));
        edge_path.cubic_to(
            pt(a.0 + dx * 0.5, a.1),
            pt(b.0 - dx * 0.5, b.1),
            pt(b.0, b.1),
        );
        heads.move_to(pt(b.0, b.1));
        heads.line_to(pt(b.0 - 9.0, b.1 - 4.0));
        heads.line_to(pt(b.0 - 9.0, b.1 + 4.0));
        heads.close();
    }
    ops.push(stroke(
        edge_path,
        style(2.0, Join::Round, Cap::Round, 10.0),
        solid(120, 120, 130, 255),
    ));
    ops.push(fill(heads, FillRule::NonZero, solid(120, 120, 130, 255)));
    let mut boxes = Path::new();
    let mut dots = Path::new();
    for (x, y) in &centres {
        boxes.rect(px(x - 28.0), px(y - 14.0), px(56.0), px(28.0));
        dots.arc(
            pt(x - 20.0, *y),
            Fx::from_px(3),
            Angle::from_units(0),
            Angle::from_units(TURN),
            false,
        );
        dots.close();
    }
    ops.push(fill(
        boxes.clone(),
        FillRule::NonZero,
        solid(235, 235, 240, 255),
    ));
    ops.push(stroke(
        boxes,
        style(1.5, Join::Miter, Cap::Butt, 10.0),
        solid(40, 40, 50, 255),
    ));
    ops.push(fill(dots, FillRule::NonZero, palette(2)));
    DisplayList::new(size(1920, 1080), ops)
}

/// A sheet of icons: each a filled circle, a curved glyph and a stroked frame.
fn icons(n: u32) -> DisplayList {
    let mut ops = Vec::new();
    let cols = 40u32;
    for i in 0..n {
        let (cx, cy) = (
            f64::from(i % cols) * 40.0 + 20.0,
            f64::from(i / cols) * 40.0 + 20.0,
        );
        let mut shape = Path::new();
        shape.arc(
            pt(cx, cy),
            Fx::from_px(9),
            Angle::from_units(0),
            Angle::from_units(TURN),
            false,
        );
        shape.close();
        shape.move_to(pt(cx - 6.0, cy + 2.0));
        shape.quad_to(pt(cx, cy - 10.0), pt(cx + 6.0, cy + 2.0));
        shape.cubic_to(
            pt(cx + 8.0, cy + 8.0),
            pt(cx - 8.0, cy + 8.0),
            pt(cx - 6.0, cy + 2.0),
        );
        shape.close();
        ops.push(fill(shape.clone(), FillRule::EvenOdd, palette(i as usize)));
        ops.push(stroke(
            shape,
            style(1.5, Join::Round, Cap::Round, 10.0),
            solid(20, 20, 20, 255),
        ));
    }
    DisplayList::new(size(1600, 384), ops)
}

/// Map-style drawing: long polylines (roads, borders) and many polygons.
fn map(lines: u32, points: u32, polygons: u32) -> DisplayList {
    let mut rng = Lcg::new(0x3A9);
    let mut ops = Vec::new();
    for k in 0..polygons {
        let (cx, cy) = (f64::from(rng.below(1920)), f64::from(rng.below(1080)));
        let mut p = Path::new();
        for j in 0..150u32 {
            let a = f64::from(j) * std::f64::consts::TAU / 150.0;
            let r = 18.0 + f64::from(rng.below(20));
            let q = pt(cx + r * cos(a), cy + r * sin(a));
            if j == 0 {
                p.move_to(q);
            } else {
                p.line_to(q);
            }
        }
        p.close();
        ops.push(fill(
            p,
            FillRule::EvenOdd,
            solid(200, 220, 200, 255 - (k % 3) as u8 * 30),
        ));
    }
    for k in 0..lines {
        let (mut x, mut y) = (f64::from(rng.below(1920)), f64::from(rng.below(1080)));
        let mut dir = f64::from(rng.below(628)) / 100.0;
        let mut p = Path::new();
        p.move_to(pt(x, y));
        for _ in 0..points {
            dir += (f64::from(rng.below(201)) - 100.0) / 400.0;
            x += 1.6 * cos(dir);
            y += 1.6 * sin(dir);
            p.line_to(pt(x, y));
        }
        ops.push(stroke(
            p,
            style(1.0, Join::Miter, Cap::Butt, 4.0),
            palette(k as usize),
        ));
    }
    DisplayList::new(size(1920, 1080), ops)
}

/// Heavily dashed art: dashes are short two-point subpaths, as a producer
/// without a dash op has to send them.
fn dashed(spirals: u32, dashes: u32) -> DisplayList {
    let mut ops = Vec::new();
    for s in 0..spirals {
        let mut p = Path::new();
        let (cx, cy) = (
            200.0 + f64::from(s % 6) * 240.0,
            60.0 + f64::from(s / 6) * 100.0,
        );
        for d in 0..dashes {
            let a = f64::from(d) * 0.21;
            let r = 4.0 + f64::from(d) * 0.05 + f64::from(s % 3);
            p.move_to(pt(cx + r * cos(a), cy + r * sin(a)));
            let a2 = a + 0.1;
            p.line_to(pt(cx + r * cos(a2), cy + r * sin(a2)));
        }
        ops.push(stroke(
            p,
            style(2.5, Join::Round, Cap::Round, 10.0),
            palette(s as usize),
        ));
    }
    let mut grid = Path::new();
    for row in 0..48 {
        for col in 0..100 {
            let (x, y) = (f64::from(col) * 16.0, f64::from(row) * 8.0);
            grid.move_to(pt(x, y));
            grid.line_to(pt(x + 8.0, y));
        }
    }
    ops.push(stroke(
        grid,
        style(1.0, Join::Miter, Cap::Butt, 10.0),
        solid(90, 90, 90, 255),
    ));
    DisplayList::new(size(1600, 384), ops)
}

/// Strokes that are expensive per segment: very wide, round, mitred at the
/// largest limit, and concentric circles.
fn heavy_strokes() -> DisplayList {
    let mut rng = Lcg::new(0xBEEF);
    let mut ops = Vec::new();
    for k in 0..6u32 {
        let mut p = Path::new();
        for j in 0..2000u32 {
            let t = f64::from(j) / 2000.0;
            p.line_to(pt(t * 1600.0, 192.0 + 150.0 * sin(t * 20.0 + f64::from(k))));
        }
        ops.push(stroke(
            p,
            style(24.0 + f64::from(k) * 30.0, Join::Round, Cap::Round, 10.0),
            solid(40 + 30 * u8::try_from(k).unwrap_or(0), 90, 200, 90),
        ));
    }
    let mut zig = Path::new();
    for j in 0..3000u32 {
        zig.line_to(pt(
            f64::from(j) * 0.53,
            100.0 + if j % 2 == 0 { 0.0 } else { 60.0 } + f64::from(rng.below(8)),
        ));
    }
    ops.push(stroke(
        zig,
        style(30.0, Join::Miter, Cap::Square, 64.0),
        solid(200, 60, 60, 160),
    ));
    let mut rings = Path::new();
    for r in 1..=40 {
        rings.arc(
            pt(800.0, 192.0),
            Fx::from_px(r * 4),
            Angle::from_units(0),
            Angle::from_units(TURN),
            false,
        );
        rings.close();
    }
    ops.push(stroke(
        rings,
        style(12.0, Join::Round, Cap::Round, 10.0),
        solid(20, 160, 100, 120),
    ));
    DisplayList::new(size(1600, 384), ops)
}

/// The whole corpus, in a stable order.
#[must_use]
pub fn workloads() -> Vec<Workload> {
    vec![
        Workload {
            name: "series_chart_48k",
            what: "6 series x 8000 points, 2 areas, gridlines, a 200x24-cell block",
            list: series_chart(6, 8_000, 2, 1),
        },
        Workload {
            name: "series_chart_120k",
            what: "12 series x 10000 points, 2 areas: the dense ceiling",
            list: series_chart(12, 10_000, 2, 2),
        },
        Workload {
            name: "scatter_8k",
            what: "8000 filled dots in 8 groups",
            list: scatter(8_000),
        },
        Workload {
            name: "diagram_500",
            what: "500 nodes, 1200 curved edges with arrowheads, 1920x1080",
            list: diagram(500, 1_200),
        },
        Workload {
            name: "icons_400",
            what: "400 icons, each a fill and a stroke of 3 curve kinds",
            list: icons(400),
        },
        Workload {
            name: "map_lines",
            what: "60 polylines x 2000 points and 300 polygons, 1920x1080",
            list: map(60, 2_000, 300),
        },
        Workload {
            name: "dashed_art",
            what: "30 spirals x 800 dashes plus a 4800-dash grid",
            list: dashed(30, 800),
        },
        Workload {
            name: "heavy_strokes",
            what: "wide round strokes, miter limit 64 zigzag, 40 ring strokes",
            list: heavy_strokes(),
        },
    ]
}

/// The sizes every workload is also costed at: its own, and a wide one.
#[must_use]
pub fn sizes_for(list: &DisplayList) -> Vec<Size> {
    vec![list.size(), size(3200, 960)]
}
