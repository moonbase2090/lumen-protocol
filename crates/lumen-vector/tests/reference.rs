//! The exact-area reference checked against things known without it: pixel
//! values worked by hand, polygon areas from the shoelace formula, and a
//! brute-force point sampling of self-crossing shapes under both rules.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::many_single_char_names,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation
)]

mod support;

use lumen_vector::flatten::{DEFAULT_TOLERANCE, flatten_fill};
use lumen_vector::{FillRule, Fx, Point, Segment, Size};
use support::corpus::{Lcg, cases};
use support::reference::{apply_rule, contract, coverage, render, signed_area, to_u8};

/// A point in pixels, which must be a multiple of 1/256.
fn p(x: f64, y: f64) -> Point {
    let raw = |v: f64| {
        let r = v * 256.0;
        assert!(r.fract().abs() < 1e-9, "{v} is not on the 1/256 grid");
        Fx::from_raw(r as i32)
    };
    Point::new(raw(x), raw(y))
}

/// The closed outline through `pts`.
fn polygon(pts: &[(f64, f64)]) -> Vec<Segment> {
    (0..pts.len())
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            Segment::new(p(a.0, a.1), p(b.0, b.1))
        })
        .collect()
}

/// The signed area the segments enclose, each region counted by its winding.
fn shoelace(segs: &[Segment]) -> f64 {
    segs.iter()
        .map(|s| {
            let (x0, y0, x1, y1) = (
                s.p0.x.to_f64(),
                s.p0.y.to_f64(),
                s.p1.x.to_f64(),
                s.p1.y.to_f64(),
            );
            x0 * y1 - x1 * y0
        })
        .sum::<f64>()
        / 2.0
}

/// The outline of a corpus case before the clip. The clip drops horizontal
/// segments (they bound no area for a rasterizer) and moves parts outside the
/// block onto its edges, so only the unclipped outline has a shoelace area.
fn unclipped(case: &support::corpus::Case) -> Vec<Segment> {
    let mut flat = Vec::new();
    flatten_fill(&case.path, DEFAULT_TOLERANCE, &mut flat);
    flat
}

fn total(size: Size, segs: &[Segment], rule: FillRule) -> f64 {
    coverage(size, segs, rule).iter().sum()
}

#[test]
fn halves_round_up_and_the_rest_to_nearest() {
    assert_eq!(to_u8(0.5), 128);
    assert_eq!(to_u8(0.0), 0);
    assert_eq!(to_u8(1.0), 255);
    assert_eq!(to_u8(1.5), 255);
    assert_eq!(to_u8(-0.5), 0);
    assert_eq!(to_u8(1.0 / 255.0 * 0.49), 0);
    assert_eq!(to_u8(1.0 / 255.0 * 0.51), 1);
}

#[test]
fn a_half_pixel_triangle_is_exactly_one_half() {
    let size = Size::new(2, 2).unwrap();
    let segs = polygon(&[(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)]);
    let a = coverage(size, &segs, FillRule::NonZero);
    assert!((a[0] - 0.5).abs() < 1e-12, "{a:?}");
    assert_eq!(&a[1..], &[0.0, 0.0, 0.0]);
    assert_eq!(
        render(size, &segs, FillRule::NonZero).coverage,
        vec![128, 0, 0, 0]
    );
}

#[test]
fn a_rectangle_at_fractional_offsets_covers_each_pixel_by_its_overlap() {
    let size = Size::new(3, 2).unwrap();
    // x from 0.25 to 2.75, y from 0.5 to 1.25.
    let segs = polygon(&[(0.25, 0.5), (2.75, 0.5), (2.75, 1.25), (0.25, 1.25)]);
    let a = coverage(size, &segs, FillRule::NonZero);
    let want = [0.75 * 0.5, 0.5, 0.75 * 0.5, 0.75 * 0.25, 0.25, 0.75 * 0.25];
    for (got, want) in a.iter().zip(want) {
        assert!((got - want).abs() < 1e-12, "{a:?}");
    }
}

#[test]
fn drawing_a_square_twice_is_full_under_non_zero_and_empty_under_even_odd() {
    let size = Size::new(4, 4).unwrap();
    let mut segs = polygon(&[(1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (1.0, 3.0)]);
    segs.extend(polygon(&[(1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (1.0, 3.0)]));
    assert!((total(size, &segs, FillRule::NonZero) - 4.0).abs() < 1e-12);
    assert!(total(size, &segs, FillRule::EvenOdd).abs() < 1e-12);
    // Drawn the other way round, the second cancels the first.
    let mut cancel = polygon(&[(1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (1.0, 3.0)]);
    cancel.extend(polygon(&[(1.0, 1.0), (1.0, 3.0), (3.0, 3.0), (3.0, 1.0)]));
    assert!(total(size, &cancel, FillRule::NonZero).abs() < 1e-12);
}

#[test]
fn simple_polygons_cover_their_shoelace_area() {
    let size = Size::new(40, 30).unwrap();
    // A triangle with sloped edges at awkward fractions.
    let tri = polygon(&[(1.5, 2.25), (37.75, 9.5), (12.125, 28.875)]);
    // A 64-sided circle approximation, vertices on the 1/256 grid.
    let circle: Vec<(f64, f64)> = (0..64)
        .map(|k| {
            let t = f64::from(k) * std::f64::consts::TAU / 64.0;
            let snap = |v: f64| (v * 256.0).round() / 256.0;
            (snap(20.0 + 11.3 * t.cos()), snap(15.0 + 11.3 * t.sin()))
        })
        .collect();
    let circle = polygon(&circle);
    // A sliver far below a pixel wide.
    let sliver = polygon(&[(5.0, 1.0), (5.0 + 3.0 / 256.0, 29.0), (6.0, 29.0)]);
    for (name, segs) in [("triangle", tri), ("circle", circle), ("sliver", sliver)] {
        for rule in [FillRule::NonZero, FillRule::EvenOdd] {
            let got = total(size, &segs, rule);
            let want = shoelace(&segs).abs();
            assert!(
                (got - want).abs() < 1e-9,
                "{name} {rule:?}: {got} vs {want}"
            );
        }
        let a = coverage(size, &segs, FillRule::NonZero);
        assert!(
            a.iter().all(|&v| (-1e-12..=1.0 + 1e-12).contains(&v)),
            "{name}"
        );
    }
}

#[test]
fn the_corpus_star_splits_by_rule_as_its_windings_say() {
    // A pentagram's points wind once and its centre twice, so the shoelace
    // area is points + 2 centre, non-zero covers points + centre and even-odd
    // covers the points only: 2 · non-zero − even-odd = |shoelace|.
    for case in cases().unwrap() {
        if case.name != "star_nonzero" {
            continue;
        }
        let segs = case.segments();
        let nz = total(case.size, &segs, FillRule::NonZero);
        let eo = total(case.size, &segs, FillRule::EvenOdd);
        let s = shoelace(&unclipped(&case)).abs();
        assert!(((2.0 * nz - eo) - s).abs() < 1e-6 * s, "{nz} {eo} {s}");
        assert!(nz > eo + 1000.0, "the centre is large: {nz} {eo}");
    }
}

#[test]
fn corpus_cases_without_overlaps_cover_their_area() {
    for case in cases().unwrap() {
        let block = f64::from(case.size.width()) * f64::from(case.size.height());
        let want = match case.name {
            // Inside the block and not overlapping themselves.
            "bars" | "dots" | "slivers" | "cell_triangle" => shoelace(&unclipped(&case)).abs(),
            // The block, and a rectangle covering it with room to spare.
            "full_block" | "overshoot" => block,
            _ => continue,
        };
        let got = total(case.size, &case.segments(), case.rule);
        assert!(
            (got - want).abs() < 1e-6 * want.max(1.0),
            "{}: {got} vs {want}",
            case.name
        );
    }
}

/// The winding at `(x, y)`: the segments crossing the ray to its left,
/// down-going +1, up-going -1.
fn winding_at(segs: &[Segment], x: f64, y: f64) -> i32 {
    let mut w = 0;
    for s in segs {
        let (x0, y0, x1, y1) = (
            s.p0.x.to_f64(),
            s.p0.y.to_f64(),
            s.p1.x.to_f64(),
            s.p1.y.to_f64(),
        );
        let (lo, hi) = if y0 < y1 { (y0, y1) } else { (y1, y0) };
        if y >= lo && y < hi {
            let xc = x0 + (x1 - x0) * (y - y0) / (y1 - y0);
            if xc < x {
                w += if y1 > y0 { 1 } else { -1 };
            }
        }
    }
    w
}

#[test]
fn self_crossing_shapes_match_point_sampling_under_both_rules() {
    const N: u32 = 64;
    let size = Size::new(8, 8).unwrap();
    let mut rng = Lcg::new(77);
    for case in 0..12 {
        // A random closed walk of 9 points, crossing itself.
        let pts: Vec<(f64, f64)> = (0..9)
            .map(|_| {
                (
                    f64::from(rng.below(8 * 256 + 1)) / 256.0,
                    f64::from(rng.below(8 * 256 + 1)) / 256.0,
                )
            })
            .collect();
        let segs = polygon(&pts);
        for rule in [FillRule::NonZero, FillRule::EvenOdd] {
            let exact = coverage(size, &segs, rule);
            for py in 0..8u32 {
                for px in 0..8u32 {
                    let mut hits = 0;
                    for sy in 0..N {
                        for sx in 0..N {
                            let x = f64::from(px) + (f64::from(sx) + 0.5) / f64::from(N);
                            let y = f64::from(py) + (f64::from(sy) + 0.5) / f64::from(N);
                            let w = winding_at(&segs, x, y);
                            let inside = match rule {
                                FillRule::NonZero => w != 0,
                                FillRule::EvenOdd => w % 2 != 0,
                            };
                            hits += u32::from(inside);
                        }
                    }
                    let sampled = f64::from(hits) / f64::from(N * N);
                    let a = exact[(py * 8 + px) as usize];
                    // Each edge through a pixel can misplace about one row of
                    // the 64 x 64 samples; the worst seen here is under 0.02.
                    assert!(
                        (a - sampled).abs() <= 0.05,
                        "case {case} {rule:?} pixel {px},{py}: exact {a} sampled {sampled}"
                    );
                }
            }
            let sum_exact: f64 = exact.iter().sum();
            assert!(sum_exact >= 0.0);
        }
    }
}

#[test]
fn the_rule_maps_winding_area_as_the_contract_says() {
    let nz = |a| apply_rule(a, FillRule::NonZero);
    let eo = |a| apply_rule(a, FillRule::EvenOdd);
    assert_eq!(
        (nz(0.25), nz(-0.25), nz(1.5), nz(-3.0)),
        (0.25, 0.25, 1.0, 1.0)
    );
    assert_eq!(
        (eo(0.25), eo(1.0), eo(1.5), eo(2.0), eo(-2.25)),
        (0.25, 1.0, 0.5, 0.0, 0.25)
    );
}

#[test]
fn winding_areas_sum_to_the_signed_shoelace_area() {
    // Every region counted by its winding, the self-crossing star included.
    let size = Size::new(40, 30).unwrap();
    let tri = polygon(&[(1.5, 2.25), (37.75, 9.5), (12.125, 28.875)]);
    let back = polygon(&[(12.125, 28.875), (37.75, 9.5), (1.5, 2.25)]);
    let star = polygon(&[
        (20.0, 1.0),
        (31.0, 27.0),
        (3.0, 10.5),
        (37.0, 10.5),
        (9.0, 27.0),
    ]);
    let mut rng = Lcg::new(9);
    let walk: Vec<(f64, f64)> = (0..30)
        .map(|_| {
            (
                f64::from(rng.below(40 * 256)) / 256.0,
                f64::from(rng.below(30 * 256)) / 256.0,
            )
        })
        .collect();
    let walk = polygon(&walk);
    for (name, segs) in [
        ("triangle", tri),
        ("reversed", back),
        ("star", star),
        ("walk", walk),
    ] {
        let got: f64 = signed_area(size, &segs).iter().sum();
        let want = shoelace(&segs);
        assert!(
            (got.abs() - want.abs()).abs() < 1e-9,
            "{name}: {got} vs {want}"
        );
    }
}

#[test]
fn the_contract_is_the_exact_area_where_windings_do_not_mix() {
    for case in cases().unwrap() {
        if ![
            "bars",
            "dots",
            "area_cubic",
            "slivers",
            "full_block",
            "overshoot",
            "cell_triangle",
        ]
        .contains(&case.name)
        {
            continue;
        }
        let segs = case.segments();
        let c = contract(case.size, &segs, case.rule);
        let e = coverage(case.size, &segs, case.rule);
        let worst = c
            .iter()
            .zip(&e)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max);
        assert!(worst < 1e-9, "{}: {worst}", case.name);
    }
}

#[test]
fn where_windings_mix_the_contract_counts_winding_not_inside_area() {
    // A square drawn twice the same way from x = 1.5: pixel 1 of each row is
    // half at winding 2 and half at 0.
    let size = Size::new(4, 3).unwrap();
    let sq = [(1.5, 0.0), (3.0, 0.0), (3.0, 3.0), (1.5, 3.0)];
    let mut segs = polygon(&sq);
    segs.extend(polygon(&sq));
    let nz = render(size, &segs, FillRule::NonZero).coverage;
    let eo = render(size, &segs, FillRule::EvenOdd).coverage;
    let exact_nz: Vec<u8> = coverage(size, &segs, FillRule::NonZero)
        .into_iter()
        .map(to_u8)
        .collect();
    let exact_eo: Vec<u8> = coverage(size, &segs, FillRule::EvenOdd)
        .into_iter()
        .map(to_u8)
        .collect();
    // Row 0: pixel 0 empty, pixel 1 half at winding 2, pixel 2 all at 2.
    assert_eq!(&nz[..4], &[0, 255, 255, 0]);
    assert_eq!(&exact_nz[..4], &[0, 128, 255, 0]);
    assert_eq!(&eo[..4], &[0, 255, 0, 0]);
    assert_eq!(&exact_eo[..4], &[0, 0, 0, 0]);
}
