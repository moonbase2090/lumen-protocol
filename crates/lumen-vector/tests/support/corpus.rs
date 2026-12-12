//! The fixed set of fills every rasterizer is run on.
//!
//! The main block is 200 by 24 terminal cells of 8 by 16 pixels: 1600 by 384.
//! Cases are built from the public display-list path API and flattened and
//! clipped by the shared code, so a rasterizer sees what the pipeline gives it.

use lumen_vector::FillRule;
use lumen_vector::clip::clip;
use lumen_vector::flatten::{DEFAULT_TOLERANCE, flatten_fill};
use lumen_vector::geom::BadSize;
use lumen_vector::list::{Angle, TURN};
use lumen_vector::{Fx, Path, Point, Segment, Size};

/// Width of the benchmark block, in cells.
pub const CELLS_WIDE: u32 = 200;
/// Height of the benchmark block, in cells.
pub const CELLS_HIGH: u32 = 24;
/// Pixels per cell, horizontally.
pub const CELL_W: u32 = 8;
/// Pixels per cell, vertically.
pub const CELL_H: u32 = 16;

/// One fill: a path, the rule, and the block it is clipped to.
#[derive(Clone, Debug)]
pub struct Case {
    /// A short stable name; golden files are named after it.
    pub name: &'static str,
    /// The block.
    pub size: Size,
    /// The outline.
    pub path: Path,
    /// Which points are inside.
    pub rule: FillRule,
}

impl Case {
    /// The segments a rasterizer is given: flattened at the default tolerance,
    /// then clipped to the block.
    #[must_use]
    pub fn segments(&self) -> Vec<Segment> {
        let mut flat = Vec::new();
        flatten_fill(&self.path, DEFAULT_TOLERANCE, &mut flat);
        let mut out = Vec::with_capacity(flat.len());
        clip(self.size, &flat, &mut out);
        out
    }
}

/// The 200 by 24 cell block.
///
/// # Errors
///
/// [`BadSize`] if the constants were ever set outside the allowed range.
pub fn bench_size() -> Result<Size, BadSize> {
    Size::new(CELLS_WIDE * CELL_W, CELLS_HIGH * CELL_H)
}

/// A small deterministic generator (a 64-bit LCG): same seed, same corpus.
#[derive(Clone, Debug)]
pub struct Lcg(u64);

impl Lcg {
    /// A generator from `seed`.
    #[must_use]
    pub const fn new(seed: u64) -> Lcg {
        Lcg(seed)
    }

    /// The next value in `0 .. bound` (`bound` of zero gives zero).
    pub fn below(&mut self, bound: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        if bound == 0 {
            return 0;
        }
        u32::try_from((self.0 >> 33) % u64::from(bound)).unwrap_or(0)
    }
}

fn px(x: u32, y: u32) -> Point {
    Point::px(i32::try_from(x).unwrap_or(0), i32::try_from(y).unwrap_or(0))
}

fn fpx(v: u32) -> Fx {
    Fx::from_px(i32::try_from(v).unwrap_or(0))
}

/// A path of `n` points on a random walk inside `size`, closed.
#[must_use]
pub fn random_polygon(rng: &mut Lcg, size: Size, n: u32, step: u32) -> Path {
    let mut path = Path::new();
    let (mut x, mut y) = (size.width() / 2, size.height() / 2);
    path.move_to(px(x, y));
    for _ in 0..n {
        let dx = rng.below(2 * step + 1);
        let dy = rng.below(2 * step + 1);
        x = (x + dx).saturating_sub(step).min(size.width());
        y = (y + dy).saturating_sub(step).min(size.height());
        path.line_to(px(x, y));
    }
    path.close();
    path
}

/// Every case, in a stable order.
///
/// # Errors
///
/// [`BadSize`] if the block constants are out of range.
pub fn cases() -> Result<Vec<Case>, BadSize> {
    let size = bench_size()?;
    let (w, h) = (size.width(), size.height());
    let mut out = Vec::new();

    // Chart bars: forty rectangles of varied height, one subpath each.
    let mut bars = Path::new();
    for i in 0..40u32 {
        let bh = 20 + (i * 37) % (h - 40);
        bars.rect(fpx(10 + i * 39), fpx(h - 10 - bh), fpx(30), fpx(bh));
    }
    out.push(Case {
        name: "bars",
        size,
        path: bars,
        rule: FillRule::NonZero,
    });

    // Chart dots: sixty full circles.
    let mut dots = Path::new();
    for i in 0..60u32 {
        let c = px(30 + i * 25, 40 + (i * 53) % (h - 80));
        dots.arc(
            c,
            Fx::from_px(9),
            Angle::from_units(0),
            Angle::from_units(TURN),
            false,
        );
        dots.close();
    }
    out.push(Case {
        name: "dots",
        size,
        path: dots,
        rule: FillRule::NonZero,
    });

    // A smooth line chart as one area: 100 cubic pieces, closed along the base.
    let mut area = Path::new();
    area.move_to(px(0, h));
    area.line_to(px(0, h / 2));
    for i in 0..100u32 {
        let x0 = i * 16;
        let hi = h / 4 + (i * 29) % (h / 2);
        area.cubic_to(
            px(x0 + 5, hi),
            px(x0 + 11, h - hi / 2),
            px(x0 + 16, h / 2 + (i % 7) * 8),
        );
    }
    area.line_to(px(w, h));
    area.close();
    out.push(Case {
        name: "area_cubic",
        size,
        path: area,
        rule: FillRule::NonZero,
    });

    // A five-point star, drawn through itself: the two rules differ.
    for (name, rule) in [
        ("star_nonzero", FillRule::NonZero),
        ("star_evenodd", FillRule::EvenOdd),
    ] {
        let mut star = Path::new();
        let (cx, cy, r) = (
            f64::from(w) / 2.0,
            f64::from(h) / 2.0,
            f64::from(h) / 2.0 - 8.0,
        );
        for k in 0..5u32 {
            let a = f64::from(k * 2) * std::f64::consts::TAU / 5.0 - std::f64::consts::FRAC_PI_2;
            let p = match (
                Fx::from_f64(cx + r * a.cos()),
                Fx::from_f64(cy + r * a.sin()),
            ) {
                (Ok(x), Ok(y)) => Point::new(x, y),
                _ => Point::default(),
            };
            if k == 0 {
                star.move_to(p);
            } else {
                star.line_to(p);
            }
        }
        star.close();
        out.push(Case {
            name,
            size,
            path: star,
            rule,
        });
    }

    // Slivers: long thin triangles, far below a pixel wide.
    let mut slivers = Path::new();
    for i in 0..30u32 {
        let x = 20 + i * 50;
        slivers.move_to(px(x, 4));
        slivers.line_to(Point::new(
            Fx::from_px(i32::try_from(x).unwrap_or(0)).saturating_add(Fx::from_raw(3)),
            Fx::from_px(i32::try_from(h - 4).unwrap_or(0)),
        ));
        slivers.line_to(px(x + 1, h - 4));
        slivers.close();
    }
    out.push(Case {
        name: "slivers",
        size,
        path: slivers,
        rule: FillRule::NonZero,
    });

    // The block itself, and a rectangle running far outside it (clipped).
    let mut full = Path::new();
    full.rect(Fx::ZERO, Fx::ZERO, fpx(w), fpx(h));
    out.push(Case {
        name: "full_block",
        size,
        path: full,
        rule: FillRule::NonZero,
    });
    let mut over = Path::new();
    over.rect(
        Fx::from_px(-5000),
        Fx::from_px(-5000),
        Fx::from_px(10_000),
        Fx::from_px(10_000),
    );
    out.push(Case {
        name: "overshoot",
        size,
        path: over,
        rule: FillRule::EvenOdd,
    });

    // Many short segments: a stand-in for the heaviest frame admission lets in.
    let mut rng = Lcg::new(0x00C0_FFEE);
    out.push(Case {
        name: "walk_dense",
        size,
        path: random_polygon(&mut rng, size, 20_000, 24),
        rule: FillRule::EvenOdd,
    });
    out.push(Case {
        name: "walk_nonzero",
        size,
        path: random_polygon(&mut rng, size, 2_000, 120),
        rule: FillRule::NonZero,
    });

    // A small block: a single cell, for the per-call overhead floor.
    if let Ok(cell) = Size::new(CELL_W, CELL_H) {
        let mut tri = Path::new();
        tri.move_to(px(0, 0));
        tri.line_to(px(CELL_W, CELL_H / 2));
        tri.line_to(px(1, CELL_H));
        tri.close();
        out.push(Case {
            name: "cell_triangle",
            size: cell,
            path: tri,
            rule: FillRule::NonZero,
        });
    }
    Ok(out)
}
