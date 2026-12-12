//! The dense rasterizer against exact areas and an independent supersampled
//! reference, fed through the shared block clip as the pipeline feeds it.

// A test that cannot build its fixture fails, which is what expect says.
#![allow(clippy::expect_used)]
// Geometry reads best with its usual one-letter names.
#![allow(clippy::many_single_char_names)]

use lumen_vector::clip::clip;
use lumen_vector::dense::Dense;
use lumen_vector::fixed::ONE_RAW;
use lumen_vector::{
    CoverageSink, FillRule, Fx, Paint, PaintSink, PixelRect, Point, RasterError, Rasterizer, Rgba8,
    Segment, Size, Surface,
};

const ONE: i32 = ONE_RAW;

fn pt(x: i32, y: i32) -> Point {
    Point::new(Fx::from_raw(x), Fx::from_raw(y))
}

/// The closed outline through `pts`.
fn outline(pts: &[Point]) -> Vec<Segment> {
    pts.iter()
        .zip(pts.iter().cycle().skip(1))
        .map(|(&a, &b)| Segment::new(a, b))
        .collect()
}

fn rect(x0: i32, y0: i32, x1: i32, y1: i32) -> Vec<Segment> {
    outline(&[pt(x0, y0), pt(x1, y0), pt(x1, y1), pt(x0, y1)])
}

/// Collects coverage into a grid and counts how often each pixel is sent.
struct Grid {
    w: usize,
    cov: Vec<u8>,
    sent: Vec<u32>,
}

impl Grid {
    fn new(size: Size) -> Grid {
        let n = usize::try_from(size.pixels()).expect("pixels");
        Grid {
            w: usize::try_from(size.width()).expect("width"),
            cov: vec![0; n],
            sent: vec![0; n],
        }
    }

    fn at(&self, x: usize, y: usize) -> u8 {
        self.cov[y * self.w + x]
    }
}

impl CoverageSink for Grid {
    fn span(&mut self, y: u32, x: u32, coverage: &[u8]) {
        let start = usize::try_from(y).expect("y") * self.w + usize::try_from(x).expect("x");
        for (k, &c) in coverage.iter().enumerate() {
            self.cov[start + k] = c;
            self.sent[start + k] += 1;
        }
    }
}

fn size(w: u32, h: u32) -> Size {
    Size::new(w, h).expect("size")
}

/// Clip `segs` to the block and fill them, as the pipeline does.
fn fill_with(d: &mut Dense, s: Size, segs: &[Segment], rule: FillRule) -> Grid {
    let mut clipped = Vec::new();
    clip(s, segs, &mut clipped);
    let mut grid = Grid::new(s);
    d.fill(s, &clipped, rule, &mut grid).expect("fill");
    assert!(grid.sent.iter().all(|&n| n <= 1), "a pixel was sent twice");
    grid
}

fn fill(w: u32, h: u32, segs: &[Segment], rule: FillRule) -> Grid {
    fill_with(&mut Dense::new(), size(w, h), segs, rule)
}

#[test]
fn a_pixel_aligned_rect_covers_exactly_its_pixels() {
    let g = fill(
        8,
        6,
        &rect(2 * ONE, ONE, 5 * ONE, 4 * ONE),
        FillRule::NonZero,
    );
    for y in 0..6 {
        for x in 0..8 {
            let inside = (2..5).contains(&x) && (1..4).contains(&y);
            assert_eq!(g.at(x, y), if inside { 255 } else { 0 }, "{x},{y}");
            // Pixels with no coverage are left out.
            assert_eq!(g.sent[y * 8 + x], u32::from(inside), "{x},{y}");
        }
    }
}

#[test]
fn half_pixel_edges_cover_half_and_corners_a_quarter() {
    let h = ONE / 2;
    let g = fill(
        6,
        6,
        &rect(ONE + h, ONE + h, 3 * ONE + h, 3 * ONE + h),
        FillRule::NonZero,
    );
    assert_eq!(g.at(1, 1), 64);
    assert_eq!(g.at(2, 1), 128);
    assert_eq!(g.at(1, 2), 128);
    assert_eq!(g.at(2, 2), 255);
    assert_eq!(g.at(3, 3), 64);
    assert_eq!(g.at(4, 4), 0);
}

#[test]
fn the_direction_of_an_outline_does_not_change_what_it_covers() {
    let pts = [pt(300, 40), pt(1500, 700), pt(90, 1800)];
    let mut rev = pts;
    rev.reverse();
    let a = fill(8, 8, &outline(&pts), FillRule::NonZero);
    let b = fill(8, 8, &outline(&rev), FillRule::NonZero);
    assert_eq!(a.cov, b.cov);
}

#[test]
fn even_odd_leaves_a_hole_where_nonzero_fills() {
    let mut segs = rect(0, 0, 8 * ONE, 8 * ONE);
    segs.extend(rect(2 * ONE, 2 * ONE, 6 * ONE, 6 * ONE));
    let nz = fill(8, 8, &segs, FillRule::NonZero);
    let eo = fill(8, 8, &segs, FillRule::EvenOdd);
    assert_eq!(nz.at(4, 4), 255);
    assert_eq!(eo.at(4, 4), 0);
    assert_eq!(eo.at(1, 1), 255);
    assert_eq!(nz.at(1, 1), 255);
}

#[test]
fn opposite_windings_cancel_under_nonzero() {
    let mut segs = rect(0, 0, 8 * ONE, 8 * ONE);
    segs.extend(
        rect(2 * ONE, 2 * ONE, 6 * ONE, 6 * ONE)
            .into_iter()
            .map(|s| Segment::new(s.p1, s.p0)),
    );
    let g = fill(8, 8, &segs, FillRule::NonZero);
    assert_eq!(g.at(4, 4), 0);
    assert_eq!(g.at(1, 4), 255);
}

#[test]
fn an_outline_bigger_than_the_block_covers_all_of_it() {
    let big = rect(-1_000_000, -1_000_000, 1_000_000, 1_000_000);
    let g = fill(5, 3, &big, FillRule::NonZero);
    assert!(g.cov.iter().all(|&c| c == 255));
}

#[test]
fn an_outline_outside_the_block_covers_nothing() {
    for segs in [
        rect(-50 * ONE, ONE, -10 * ONE, 3 * ONE),
        rect(10 * ONE, ONE, 50 * ONE, 3 * ONE),
        rect(ONE, -9 * ONE, 3 * ONE, -ONE),
        rect(ONE, 9 * ONE, 3 * ONE, 19 * ONE),
    ] {
        let g = fill(5, 4, &segs, FillRule::NonZero);
        assert!(g.sent.iter().all(|&n| n == 0));
    }
}

#[test]
fn a_slanted_edge_through_the_left_side_covers_what_the_cut_shape_does() {
    let tri = outline(&[pt(-4 * ONE, 0), pt(4 * ONE, 0), pt(-4 * ONE, 8 * ONE)]);
    let cut = outline(&[pt(0, 0), pt(4 * ONE, 0), pt(0, 4 * ONE)]);
    let a = fill(6, 6, &tri, FillRule::NonZero);
    let b = fill(6, 6, &cut, FillRule::NonZero);
    assert_eq!(a.cov, b.cov);
}

#[test]
fn extreme_coordinates_are_covered_without_overflow() {
    let (n, m) = (Fx::MIN.raw(), Fx::MAX.raw());
    let g = fill(
        4,
        4,
        &outline(&[pt(n, n), pt(m, n), pt(m, m), pt(n, m)]),
        FillRule::NonZero,
    );
    assert!(g.cov.iter().all(|&c| c == 255));
    // The corner-to-corner diagonal of the range crosses the block at 45
    // degrees; below it everything is covered.
    let g = fill(
        4,
        4,
        &outline(&[pt(n, n), pt(m, m), pt(n, m)]),
        FillRule::EvenOdd,
    );
    assert_eq!(g.at(0, 3), 255);
    assert_eq!(g.at(3, 0), 0);
    assert_eq!(g.at(2, 2), 128);
}

#[test]
fn input_that_breaks_the_contract_is_refused_and_leaves_nothing_behind() {
    let s = size(4, 4);
    let mut d = Dense::new();
    let mut grid = Grid::new(s);
    for bad in [
        rect(-ONE, 0, 2 * ONE, 2 * ONE),
        rect(0, 0, 5 * ONE, 2 * ONE),
        rect(0, 0, 2 * ONE, 5 * ONE),
        vec![Segment::new(pt(0, ONE), pt(2 * ONE, ONE))],
    ] {
        assert_eq!(
            d.fill(s, &bad, FillRule::NonZero, &mut grid),
            Err(RasterError::BadInput)
        );
    }
    assert!(grid.sent.iter().all(|&n| n == 0));
    let after = fill_with(&mut d, s, &rect(0, 0, ONE, ONE), FillRule::NonZero);
    assert_eq!(
        after.cov,
        fill(4, 4, &rect(0, 0, ONE, ONE), FillRule::NonZero).cov
    );
}

#[test]
fn scratch_bytes_counts_the_buffer_the_tile_masks_and_one_row_of_coverage() {
    // (width + 2) cells of 8 bytes and an 8-byte tile mask for each row, and
    // one byte per column, whatever the segment count.
    let d = Dense::new();
    let want = 3202 * 768 * 8 + 768 * 8 + 3200;
    assert_eq!(d.scratch_bytes(size(3200, 768), 0), want);
    assert_eq!(d.scratch_bytes(size(3200, 768), 1 << 40), want);
    assert_eq!(d.scratch_bytes(size(1, 1), 1), 3 * 8 + 8 + 1);
}

/// `n` copies of the same 2 x 2 pixel square at (1, 1), each wound the same way.
fn stacked_squares(n: usize) -> Vec<Segment> {
    let one = rect(ONE, ONE, 3 * ONE, 3 * ONE);
    (0..n).flat_map(|_| one.iter().copied()).collect()
}

#[test]
fn even_odd_keeps_its_parity_past_where_a_32_bit_sum_saturates() {
    // Each contour adds a full 65536 to the pixels it covers, so 32768 of them
    // fill a 32-bit sum; one more must still read as odd.
    let odd = fill(4, 4, &stacked_squares(32_769), FillRule::EvenOdd);
    let even = fill(4, 4, &stacked_squares(32_770), FillRule::EvenOdd);
    for (x, y) in [(1, 1), (2, 1), (1, 2), (2, 2)] {
        assert_eq!(odd.at(x, y), 255, "{x},{y}");
        assert_eq!(even.at(x, y), 0, "{x},{y}");
    }
    assert_eq!(odd.at(3, 1), 0);
    assert_eq!(odd.at(0, 0), 0);
}

#[test]
fn nonzero_covers_and_stops_exactly_with_many_coincident_contours() {
    let many = fill(4, 4, &stacked_squares(40_000), FillRule::NonZero);
    for y in 0..4 {
        for x in 0..4 {
            let inside = (1..3).contains(&x) && (1..3).contains(&y);
            // Coverage must not run past the right edge of the squares.
            assert_eq!(many.at(x, y), if inside { 255 } else { 0 }, "{x},{y}");
        }
    }
    // As many again wound the other way cancel them exactly.
    let mut segs = stacked_squares(40_000);
    segs.extend(
        stacked_squares(40_000)
            .into_iter()
            .map(|s| Segment::new(s.p1, s.p0)),
    );
    let cancelled = fill(4, 4, &segs, FillRule::NonZero);
    assert!(cancelled.cov.iter().all(|&c| c == 0));
}

#[test]
fn a_fill_leaves_nothing_behind_for_the_next_even_across_a_resize() {
    let a = outline(&[pt(100, 100), pt(1900, 300), pt(700, 1900)]);
    let b = rect(ONE / 3, ONE / 3, 5 * ONE, 7 * ONE);
    let mut d = Dense::new();
    fill_with(&mut d, size(8, 8), &a, FillRule::EvenOdd);
    let second = fill_with(&mut d, size(8, 8), &b, FillRule::NonZero);
    assert_eq!(second.cov, fill(8, 8, &b, FillRule::NonZero).cov);
    let resized = fill_with(&mut d, size(13, 9), &b, FillRule::NonZero);
    assert_eq!(resized.cov, fill(13, 9, &b, FillRule::NonZero).cov);
}

#[test]
fn coverage_reaches_the_surface_through_the_shared_paint_sink() {
    let s = size(4, 2);
    let mut surface = Surface::new(s);
    let mut clipped = Vec::new();
    clip(s, &rect(ONE, 0, 3 * ONE, ONE + ONE / 2), &mut clipped);
    let red = Paint::Solid(Rgba8::new(255, 0, 0, 255));
    let mut sink = PaintSink::new(&mut surface, &red);
    Dense::new()
        .fill(s, &clipped, FillRule::NonZero, &mut sink)
        .expect("fill");
    assert_eq!(
        sink.damage(),
        PixelRect {
            x0: 1,
            y0: 0,
            x1: 3,
            y1: 2
        }
    );
    assert_eq!(surface.pixel(1, 0), Some([255, 0, 0, 255]));
    assert_eq!(surface.pixel(2, 1), Some([128, 0, 0, 128]));
    assert_eq!(surface.pixel(0, 0), Some([0, 0, 0, 0]));
}

/// A deterministic generator, so the bounded property tests are repeatable.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn range(&mut self, lo: i32, hi: i32) -> i32 {
        let span = u64::try_from(i64::from(hi) - i64::from(lo)).expect("span");
        lo + i32::try_from(self.next() % span).expect("in range")
    }
}

/// Twice the signed area of a polygon, by the shoelace formula, in fixed-point
/// units squared.
fn twice_area(pts: &[Point]) -> i64 {
    pts.iter()
        .zip(pts.iter().cycle().skip(1))
        .map(|(a, b)| {
            i64::from(a.x.raw()) * i64::from(b.y.raw())
                - i64::from(b.x.raw()) * i64::from(a.y.raw())
        })
        .sum()
}

#[test]
fn the_coverage_of_a_triangle_sums_to_its_area() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let (w, h) = (24_u32, 16_u32);
    let mut d = Dense::new();
    for _ in 0..500 {
        let pts: Vec<Point> = (0..3)
            .map(|_| pt(rng.range(0, 24 * ONE), rng.range(0, 16 * ONE)))
            .collect();
        let g = fill_with(&mut d, size(w, h), &outline(&pts), FillRule::NonZero);
        let sum: i64 = g.cov.iter().map(|&c| i64::from(c)).sum();
        let lit = i64::try_from(g.cov.iter().filter(|&&c| c != 0).count()).expect("count");
        // Area in pixels times 255. Each pixel's alpha is rounded by at most
        // a half, and each edge loses at most one unit of floor division a row.
        let want = twice_area(&pts).abs() * 255 / (2 * i64::from(ONE) * i64::from(ONE));
        let slack = lit / 2 + 3 * i64::from(h) + 2;
        assert!((sum - want).abs() <= slack, "{pts:?}: {sum} vs {want}");
    }
}

/// The share of 16 x 16 sample points inside the outline at pixel `x`, `y`, as
/// an alpha, by counting the winding of each sample with exact integers.
fn sampled(segs: &[Segment], rule: FillRule, x: i64, y: i64) -> u8 {
    let mut inside = 0;
    for sy in 0..16 {
        for sx in 0..16 {
            // Sample centers at odd multiples of 1/32 pixel, in 1/(32 ONE) units.
            let px = (x * 32 + 2 * sx + 1) * i64::from(ONE);
            let py = (y * 32 + 2 * sy + 1) * i64::from(ONE);
            let mut wind = 0;
            for s in segs {
                let (ax, ay) = (i64::from(s.p0.x.raw()) * 32, i64::from(s.p0.y.raw()) * 32);
                let (bx, by) = (i64::from(s.p1.x.raw()) * 32, i64::from(s.p1.y.raw()) * 32);
                let down = ay <= py && by > py;
                let up = by <= py && ay > py;
                if down || up {
                    // Count the edge when the sample is to its right.
                    let cross = (bx - ax) * (py - ay) - (px - ax) * (by - ay);
                    if (cross < 0) == (by > ay) {
                        wind += if down { 1 } else { -1 };
                    }
                }
            }
            let hit = match rule {
                FillRule::NonZero => wind != 0,
                FillRule::EvenOdd => wind % 2 != 0,
            };
            inside += i32::from(hit);
        }
    }
    u8::try_from((inside * 255 + 128) / 256).expect("alpha")
}

#[test]
fn coverage_matches_a_supersampled_reference_for_both_rules() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let (w, h) = (20_u32, 14_u32);
    let mut d = Dense::new();
    for round in 0..120 {
        // Self-intersecting polygons with up to 7 points, some reaching out of
        // the block on every side.
        let k = 3 + usize::try_from(rng.next() % 5).expect("small");
        let pts: Vec<Point> = (0..k)
            .map(|_| pt(rng.range(-6 * ONE, 26 * ONE), rng.range(-6 * ONE, 20 * ONE)))
            .collect();
        let segs = outline(&pts);
        let rule = if round % 2 == 0 {
            FillRule::NonZero
        } else {
            FillRule::EvenOdd
        };
        let g = fill_with(&mut d, size(w, h), &segs, rule);
        let mut total = 0_i64;
        for y in 0..h {
            for x in 0..w {
                let want = sampled(&segs, rule, i64::from(x), i64::from(y));
                let got = g.at(
                    usize::try_from(x).expect("x"),
                    usize::try_from(y).expect("y"),
                );
                let diff = (i64::from(got) - i64::from(want)).abs();
                total += diff;
                // A pixel the samples see as all in or all out is all in or all
                // out, up to a sliver an edge can cut between sample points.
                if want == 0 || want == 255 {
                    assert!(
                        diff <= 32,
                        "round {round} {pts:?} pixel {x},{y}: {got} vs {want}"
                    );
                }
            }
        }
        let mean = total / i64::from(w * h);
        assert!(mean <= 3, "round {round} {pts:?}: mean error {mean}");
    }
}

/// The signed area of `poly` inside the unit pixel at `x`, `y`, in pixels, by
/// clipping the polygon to the pixel's four sides and taking the shoelace area
/// of what is left. For a simple polygon this is the exact coverage.
fn exact_area(poly: &[(f64, f64)], x: f64, y: f64) -> f64 {
    let mut cur: Vec<(f64, f64)> = poly.to_vec();
    // Keep the side where `inside` holds, for each of the pixel's four edges.
    let sides: [(usize, f64, bool); 4] = [
        (0, x, true),
        (0, x + 1.0, false),
        (1, y, true),
        (1, y + 1.0, false),
    ];
    for (axis, at, keep_above) in sides {
        let coord = |p: (f64, f64)| if axis == 0 { p.0 } else { p.1 };
        let inside = |p: (f64, f64)| {
            if keep_above {
                coord(p) >= at
            } else {
                coord(p) <= at
            }
        };
        let mut next = Vec::new();
        for (i, &p) in cur.iter().enumerate() {
            let q = cur[(i + 1) % cur.len()];
            if inside(p) {
                next.push(p);
            }
            if inside(p) != inside(q) {
                let t = (at - coord(p)) / (coord(q) - coord(p));
                next.push((p.0 + t * (q.0 - p.0), p.1 + t * (q.1 - p.1)));
            }
        }
        cur = next;
        if cur.is_empty() {
            return 0.0;
        }
    }
    cur.iter()
        .zip(cur.iter().cycle().skip(1))
        .map(|(a, b)| a.0 * b.1 - b.0 * a.1)
        .sum::<f64>()
        / 2.0
}

#[test]
fn simple_polygons_are_within_one_step_of_exact_area_at_every_pixel() {
    let mut rng = Rng(0x51_7cc1_b727_220a);
    let (w, h) = (24_u32, 18_u32);
    let mut d = Dense::new();
    let one = f64::from(ONE);
    for round in 0..400 {
        // Convex polygons: points on an ellipse in angle order, from slivers
        // of three points to near-circles of 40, either way round, at any
        // 1/256 pixel offset.
        let k = 3 + u32::try_from(rng.next() % 38).expect("small");
        let (cx, cy) = (
            f64::from(rng.range(4 * ONE, 20 * ONE)),
            f64::from(rng.range(4 * ONE, 14 * ONE)),
        );
        let (rx, ry) = (
            f64::from(rng.range(ONE / 4, 6 * ONE)),
            f64::from(rng.range(ONE / 8, 6 * ONE)),
        );
        let turn = f64::from(rng.range(0, 1000)) / 1000.0;
        let pts: Vec<Point> = (0..k)
            .map(|i| {
                let a = std::f64::consts::TAU * (turn + f64::from(i) / f64::from(k));
                #[allow(clippy::cast_possible_truncation)]
                let p = pt(
                    (cx + rx * a.cos()).round() as i32,
                    (cy + ry * a.sin()).round() as i32,
                );
                p
            })
            .collect();
        let pts: Vec<Point> = if round % 2 == 0 {
            pts
        } else {
            pts.into_iter().rev().collect()
        };
        let rule = if round % 3 == 0 {
            FillRule::EvenOdd
        } else {
            FillRule::NonZero
        };
        let g = fill_with(&mut d, size(w, h), &outline(&pts), rule);
        let poly: Vec<(f64, f64)> = pts
            .iter()
            .map(|p| (f64::from(p.x.raw()) / one, f64::from(p.y.raw()) / one))
            .collect();
        for y in 0..h {
            for x in 0..w {
                let a = exact_area(&poly, f64::from(x), f64::from(y)).abs().min(1.0);
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let want = (a * 255.0 + 0.5).floor() as u8;
                let got = g.at(
                    usize::try_from(x).expect("x"),
                    usize::try_from(y).expect("y"),
                );
                assert!(
                    got.abs_diff(want) <= 1,
                    "round {round} pixel {x},{y}: {got} vs exact {a} ({want})"
                );
            }
        }
    }
}
