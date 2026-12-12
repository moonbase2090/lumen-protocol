//! The sparse rasterizer against an independent exact-area oracle: each
//! pixel's coverage is the area of the polygon clipped to that pixel's
//! square, by polygon clipping in f64, with none of the rasterizer's cell
//! arithmetic. Polygons are generated from a fixed seed, with bounded sizes.

#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::many_single_char_names
)]

use lumen_vector::clip::clip;
use lumen_vector::fixed::ONE_RAW;
use lumen_vector::sparse::Sparse;
use lumen_vector::{
    Cap, CoverageSink, DisplayList, FillRule, Fx, Join, Op, Paint, Path, PixelRect, Point,
    Prepared, RasterError, Rasterizer, Rgba8, Scratch, Segment, Size, StrokeStyle, Surface, draw,
};
use std::collections::BTreeMap;

/// Every pixel's coverage, from the spans.
struct Pixels {
    size: Size,
    got: BTreeMap<(u32, u32), u8>,
}

impl CoverageSink for Pixels {
    fn span(&mut self, y: u32, x: u32, coverage: &[u8]) {
        for (i, &c) in coverage.iter().enumerate() {
            let px = x + u32::try_from(i).unwrap();
            assert!(
                px < self.size.width() && y < self.size.height(),
                "span outside the block at ({px}, {y})"
            );
            assert!(
                self.got.insert((px, y), c).is_none(),
                "pixel ({px}, {y}) sent twice"
            );
        }
    }
}

fn pt(x: i32, y: i32) -> Point {
    Point::new(Fx::from_raw(x), Fx::from_raw(y))
}

fn outline(points: &[(i32, i32)]) -> Vec<Segment> {
    (0..points.len())
        .map(|i| {
            let (x0, y0) = points[i];
            let (x1, y1) = points[(i + 1) % points.len()];
            Segment::new(pt(x0, y0), pt(x1, y1))
        })
        .collect()
}

/// Clip to the block in shared code, then rasterize: the real pipeline.
fn render(
    sparse: &mut Sparse,
    size: Size,
    points: &[(i32, i32)],
    rule: FillRule,
) -> BTreeMap<(u32, u32), u8> {
    let mut segments = Vec::new();
    clip(size, &outline(points), &mut segments);
    let mut sink = Pixels {
        size,
        got: BTreeMap::new(),
    };
    sparse.fill(size, &segments, rule, &mut sink).unwrap();
    sink.got.retain(|_, c| *c != 0);
    sink.got
}

/// Area of the polygon inside the unit pixel at (`px`, `py`).
fn oracle(poly: &[(i32, i32)], px: u32, py: u32) -> f64 {
    let one = f64::from(ONE_RAW);
    let mut pts: Vec<(f64, f64)> = poly
        .iter()
        .map(|&(x, y)| (f64::from(x) / one, f64::from(y) / one))
        .collect();
    let (left, top) = (f64::from(px), f64::from(py));
    let planes = [
        (1.0, 0.0, left),
        (-1.0, 0.0, -(left + 1.0)),
        (0.0, 1.0, top),
        (0.0, -1.0, -(top + 1.0)),
    ];
    for (a, b, c) in planes {
        let inside = |p: (f64, f64)| a * p.0 + b * p.1 >= c;
        let mut out = Vec::new();
        for i in 0..pts.len() {
            let (p, q) = (pts[i], pts[(i + 1) % pts.len()]);
            if inside(p) {
                out.push(p);
            }
            if inside(p) != inside(q) {
                let (dp, dq) = (a * p.0 + b * p.1 - c, a * q.0 + b * q.1 - c);
                let s = dp / (dp - dq);
                out.push((p.0 + s * (q.0 - p.0), p.1 + s * (q.1 - p.1)));
            }
        }
        pts = out;
        if pts.is_empty() {
            return 0.0;
        }
    }
    let twice: f64 = (0..pts.len())
        .map(|i| {
            let ((x0, y0), (x1, y1)) = (pts[i], pts[(i + 1) % pts.len()]);
            x0 * y1 - x1 * y0
        })
        .sum();
    (twice / 2.0).abs()
}

/// A small deterministic generator.
struct Lcg(u64);
impl Lcg {
    fn below(&mut self, n: i32) -> i32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        i32::try_from((self.0 >> 33) % u64::try_from(n).unwrap()).unwrap()
    }
}

/// A simple polygon: points sorted by angle around a centre, which makes
/// it star-shaped and so never self-crossing. Points range over `lo..hi`
/// pixels in both axes.
fn star(rng: &mut Lcg, lo: i32, hi: i32) -> Vec<(i32, i32)> {
    let n = 3 + rng.below(9);
    let span = (hi - lo) * ONE_RAW;
    let c = f64::from(lo * ONE_RAW + span / 2);
    let mut pts: Vec<(i32, i32)> = (0..n)
        .map(|_| {
            (
                lo * ONE_RAW + rng.below(span),
                lo * ONE_RAW + rng.below(span),
            )
        })
        .collect();
    pts.sort_by(|a, b| {
        let ang = |p: &(i32, i32)| (f64::from(p.1) - c).atan2(f64::from(p.0) - c);
        ang(a).total_cmp(&ang(b))
    });
    pts.dedup();
    pts
}

fn check_against_oracle(seed: u64, lo: i32, hi: i32, size: Size, tolerance: f64) -> f64 {
    let mut rng = Lcg(seed);
    let mut sparse = Sparse::new();
    let mut worst = 0.0f64;
    for case in 0..300 {
        let poly = star(&mut rng, lo, hi);
        if poly.len() < 3 {
            continue;
        }
        let got = render(&mut sparse, size, &poly, FillRule::NonZero);
        for py in 0..size.height() {
            for px in 0..size.width() {
                let want = oracle(&poly, px, py) * 255.0;
                let have = f64::from(got.get(&(px, py)).copied().unwrap_or(0));
                worst = worst.max((want - have).abs());
                assert!(
                    (want - have).abs() <= tolerance,
                    "case {case} pixel ({px}, {py}): exact {want:.2}, got {have}; polygon {poly:?}"
                );
            }
        }
    }
    worst
}

#[test]
fn coverage_is_within_one_step_of_the_exact_area_of_each_pixel() {
    let worst = check_against_oracle(7, 0, 12, Size::new(12, 12).unwrap(), 1.0);
    eprintln!("worst difference from the exact area: {worst:.3} of 255");
}

#[test]
fn shapes_past_the_block_cover_exactly_their_part_inside_it() {
    // Points range from 6 pixels outside to 6 past the far side. The shared
    // clip rounds the points where it cuts an edge to the 1/256 grid, which
    // can move the line by half a grid step: half an 8-bit step more than
    // for a shape inside the block (drawn unclipped, the worst pixel of
    // this run is within one step).
    let worst = check_against_oracle(19, -6, 18, Size::new(12, 12).unwrap(), 1.5);
    eprintln!("worst difference from the exact area: {worst:.3} of 255");
}

#[test]
fn a_pixel_aligned_rect_is_full_inside_and_empty_outside() {
    let size = Size::new(10, 10).unwrap();
    let r = |x: i32, y: i32| (x * ONE_RAW, y * ONE_RAW);
    let got = render(
        &mut Sparse::new(),
        size,
        &[r(2, 3), r(7, 3), r(7, 5), r(2, 5)],
        FillRule::NonZero,
    );
    let want: BTreeMap<_, _> = (3..5)
        .flat_map(|y| (2..7).map(move |x| ((x, y), 255u8)))
        .collect();
    assert_eq!(got, want);
}

#[test]
fn even_odd_empties_the_overlap_of_two_squares_and_nonzero_fills_it() {
    let size = Size::new(8, 8).unwrap();
    let sq = |x: i32, y: i32| {
        outline(&[
            (x, y),
            (x + 4 * ONE_RAW, y),
            (x + 4 * ONE_RAW, y + 4 * ONE_RAW),
            (x, y + 4 * ONE_RAW),
        ])
    };
    let mut both = sq(0, 0);
    both.extend(sq(2 * ONE_RAW, 2 * ONE_RAW));
    let mut segments = Vec::new();
    clip(size, &both, &mut segments);
    let fill = |rule| {
        let mut sink = Pixels {
            size,
            got: BTreeMap::new(),
        };
        Sparse::new()
            .fill(size, &segments, rule, &mut sink)
            .unwrap();
        sink.got.retain(|_, c| *c != 0);
        sink.got
    };
    let (nonzero, even_odd) = (fill(FillRule::NonZero), fill(FillRule::EvenOdd));
    assert_eq!(nonzero.get(&(3, 3)), Some(&255));
    assert_eq!(even_odd.get(&(3, 3)), None, "the overlap is wound twice");
    assert_eq!(even_odd.get(&(1, 1)), Some(&255));
    assert_eq!(nonzero.len(), 16 + 16 - 4);
    assert_eq!(even_odd.len(), 16 + 16 - 8);
}

#[test]
fn reversing_every_segment_gives_the_same_coverage() {
    let mut rng = Lcg(11);
    let size = Size::new(12, 12).unwrap();
    let mut sparse = Sparse::new();
    for _ in 0..50 {
        let mut poly = star(&mut rng, 0, 12);
        let forward = render(&mut sparse, size, &poly, FillRule::EvenOdd);
        poly.reverse();
        assert_eq!(render(&mut sparse, size, &poly, FillRule::EvenOdd), forward);
    }
}

#[test]
fn input_against_the_contract_is_refused_with_nothing_sent() {
    let size = Size::new(4, 4).unwrap();
    let mut sink = Pixels {
        size,
        got: BTreeMap::new(),
    };
    let past = [Segment::new(pt(0, 0), pt(5 * ONE_RAW, ONE_RAW))];
    let level = [Segment::new(pt(0, ONE_RAW), pt(ONE_RAW, ONE_RAW))];
    let above = [Segment::new(pt(0, -1), pt(0, ONE_RAW))];
    for bad in [&past[..], &level[..], &above[..]] {
        assert_eq!(
            Sparse::new().fill(size, bad, FillRule::NonZero, &mut sink),
            Err(RasterError::BadInput)
        );
    }
    assert!(sink.got.is_empty());
}

#[test]
fn a_fill_one_column_narrower_with_the_same_segments_fits_its_scratch() {
    // The row buffers' side of the same boundary: the segments stay, and
    // each fill is exactly one column narrower than the one before, so only
    // the row buffers are one column too large (and the touched bits one
    // word too large each time the width crosses a multiple of 64).
    let column = |x: i32| {
        Segment::new(
            Point::new(Fx::from_raw(x), Fx::from_raw(0)),
            Point::new(Fx::from_raw(x), Fx::from_raw(4 * ONE_RAW)),
        )
    };
    let segments = [column(0), column(ONE_RAW / 2), column(ONE_RAW)];
    let mut reused = Sparse::new();
    for width in (1..=140).rev() {
        let size = Size::new(width, 4).unwrap();
        let mut got = Pixels {
            size,
            got: BTreeMap::new(),
        };
        assert_eq!(
            reused.fill(size, &segments, FillRule::EvenOdd, &mut got),
            Ok(()),
            "{width} wide after {}",
            width + 1
        );
        let mut fresh = Sparse::new();
        let mut want = Pixels {
            size,
            got: BTreeMap::new(),
        };
        fresh
            .fill(size, &segments, FillRule::EvenOdd, &mut want)
            .unwrap();
        assert_eq!(got.got, want.got, "{width} wide");
        assert_eq!(reused.held_bytes(), fresh.held_bytes(), "{width} wide");
    }
}

#[test]
fn a_fill_with_one_segment_fewer_at_the_same_width_fits_its_scratch() {
    // The tightest case for giving buffers back: the same block, and the
    // later fill has exactly one segment fewer, so only the segment tables
    // are one entry too large. Each fill must succeed and hold exactly what
    // a fresh rasterizer holds.
    let size = Size::new(16, 4).unwrap();
    let column = |i: i32| {
        let x = Fx::from_raw(i * ONE_RAW / 2);
        Segment::new(
            Point::new(x, Fx::from_raw(0)),
            Point::new(x, Fx::from_raw(4 * ONE_RAW)),
        )
    };
    let mut reused = Sparse::new();
    for count in (0..=12).rev() {
        let segments: Vec<Segment> = (0..count).map(column).collect();
        let mut got = Pixels {
            size,
            got: BTreeMap::new(),
        };
        assert_eq!(
            reused.fill(size, &segments, FillRule::EvenOdd, &mut got),
            Ok(()),
            "{count} segments after {}",
            count + 1
        );
        let mut fresh = Sparse::new();
        let mut want = Pixels {
            size,
            got: BTreeMap::new(),
        };
        fresh
            .fill(size, &segments, FillRule::EvenOdd, &mut want)
            .unwrap();
        assert_eq!(got.got, want.got, "{count} segments");
        assert_eq!(reused.held_bytes(), fresh.held_bytes(), "{count} segments");
    }
}

#[test]
fn a_reused_rasterizer_accepts_every_fill_a_fresh_one_accepts() {
    // Buffers left by an earlier fill must never make a later fill fail:
    // here a wide block with few segments is followed by a narrow block
    // with many, and the other way round.
    let fills = [
        (90u32, 0usize),
        (8, 40),
        (3400, 3),
        (2, 400),
        (1, 1),
        (3400, 400),
    ];
    for (i, &(w0, n0)) in fills.iter().enumerate() {
        for &(w, n) in &fills[i + 1..] {
            let mut reused = Sparse::new();
            for (width, count) in [(w0, n0), (w, n)] {
                let size = Size::new(width, 4).unwrap();
                let mut rng = Lcg(u64::from(width) * 1000 + count as u64);
                let poly: Vec<_> = (0..count)
                    .map(|_| {
                        (
                            rng.below(i32::try_from(width).unwrap() * ONE_RAW),
                            rng.below(4 * ONE_RAW),
                        )
                    })
                    .collect();
                let mut segments = Vec::new();
                clip(size, &outline(&poly), &mut segments);
                let mut want = Pixels {
                    size,
                    got: BTreeMap::new(),
                };
                let fresh = Sparse::new().fill(size, &segments, FillRule::NonZero, &mut want);
                assert_eq!(fresh, Ok(()), "fresh {width} wide, {count} points");
                let mut got = Pixels {
                    size,
                    got: BTreeMap::new(),
                };
                let again = reused.fill(size, &segments, FillRule::NonZero, &mut got);
                assert_eq!(
                    again,
                    Ok(()),
                    "{width} wide with {count} points after {w0} wide with {n0}"
                );
                assert_eq!(got.got, want.got, "{width} wide after {w0} wide");
            }
        }
    }
}

#[test]
fn held_memory_stays_within_the_charged_scratch() {
    let mut sparse = Sparse::new();
    let mut rng = Lcg(5);
    // A large fill, then small ones: buffers left over must not exceed
    // what the next fill was charged.
    for (w, h, n) in [
        (3400u32, 888u32, 400usize),
        (16, 16, 3),
        (3400, 888, 40),
        (8, 2000, 12),
        (1, 1, 3),
    ] {
        let size = Size::new(w, h).unwrap();
        let poly: Vec<_> = (0..n)
            .map(|_| {
                (
                    rng.below(i32::try_from(w).unwrap() * ONE_RAW),
                    rng.below(i32::try_from(h).unwrap() * ONE_RAW),
                )
            })
            .collect();
        let mut segments = Vec::new();
        clip(size, &outline(&poly), &mut segments);
        let mut sink = Pixels {
            size,
            got: BTreeMap::new(),
        };
        sparse
            .fill(size, &segments, FillRule::EvenOdd, &mut sink)
            .unwrap();
        let charged = sparse.scratch_bytes(size, segments.len() as u64);
        assert!(
            sparse.held_bytes() <= charged,
            "{w}x{h}, {} segments: held {} > charged {charged}",
            segments.len(),
            sparse.held_bytes()
        );
    }
}

#[test]
fn scratch_follows_the_width_and_segments_not_the_height_or_area() {
    let sparse = Sparse::new();
    // 3400 columns: a 200x24-cell block at 2x is 3400x888 pixels.
    let short = sparse.scratch_bytes(Size::new(3400, 888).unwrap(), 4);
    let tall = sparse.scratch_bytes(Size::new(3400, 16_384).unwrap(), 4);
    assert_eq!(short, tall);
    assert!(short < 3400 * 16 + 4 * 64, "{short} bytes");
    let pixels = 3400u64 * 888;
    assert!(
        short * 50 < pixels,
        "scratch {short} is not small next to a {pixels}-pixel block"
    );
}

/// Random fills and strokes, with curves, reaching past every side of a
/// 24 x 16 block (the same shape of list as the interface's band test).
fn random_list(rng: &mut Lcg) -> DisplayList {
    let mut ops = Vec::new();
    for _ in 0..4 {
        let mut path = Path::new();
        let pt = |rng: &mut Lcg| {
            Point::new(
                Fx::from_raw(rng.below(40 * ONE_RAW) - 8 * ONE_RAW),
                Fx::from_raw(rng.below(32 * ONE_RAW) - 8 * ONE_RAW),
            )
        };
        path.move_to(pt(rng));
        for _ in 0..3 + rng.below(5) {
            match rng.below(3) {
                0 => path.line_to(pt(rng)),
                1 => path.quad_to(pt(rng), pt(rng)),
                _ => path.cubic_to(pt(rng), pt(rng), pt(rng)),
            }
        }
        path.close();
        let byte = |rng: &mut Lcg, lo: i32| u8::try_from(lo + rng.below(256 - lo)).unwrap();
        let paint = Paint::Solid(Rgba8::new(byte(rng, 0), byte(rng, 0), 0, byte(rng, 100)));
        ops.push(if rng.below(3) == 0 {
            let width = Fx::from_raw(64 + rng.below(4 * ONE_RAW));
            let style = StrokeStyle::new(width, Join::Miter, Fx::from_px(10), Cap::Square).unwrap();
            Op::Stroke { path, style, paint }
        } else {
            let rule = if rng.below(2) == 0 {
                FillRule::NonZero
            } else {
                FillRule::EvenOdd
            };
            Op::Fill { path, rule, paint }
        });
    }
    DisplayList::new(Size::new(24, 16).unwrap(), ops)
}

#[test]
fn drawing_in_bands_with_the_sparse_rasterizer_paints_what_the_whole_block_paints() {
    let mut rng = Lcg(29);
    let tol = Fx::from_raw(64);
    for case in 0..60 {
        let list = random_list(&mut rng);
        let mut whole = Surface::new(list.size());
        let whole_damage = draw(
            &list,
            tol,
            &mut Sparse::new(),
            &mut whole,
            &mut Scratch::default(),
        )
        .unwrap();
        let mut prepared = Prepared::default();
        prepared.prepare(&list, tol);
        let mut sparse = Sparse::new();
        for height in [1, 2, 3, 5, 7, 16] {
            let mut banded = Surface::new(list.size());
            let mut damage = PixelRect::default();
            let mut y = 0;
            while y < 16 {
                let end = (y + height).min(16);
                damage = damage.union(
                    prepared
                        .draw_rows(y..end, &mut sparse, &mut banded)
                        .unwrap(),
                );
                y = end;
            }
            assert_eq!(banded, whole, "case {case}, bands of {height}");
            assert_eq!(damage, whole_damage, "case {case}, bands of {height}");
        }
    }
}
