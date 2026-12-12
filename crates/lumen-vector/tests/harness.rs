//! The harness checks itself, then runs every registered rasterizer through
//! the contract and property checks. All inputs are fixed and bounded.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::many_single_char_names
)]

mod support;

use std::time::Duration;

use lumen_vector::{FillRule, Rasterizer};
use support::corpus::{Lcg, bench_size, cases, random_polygon};
use support::golden::{self, Verdict};
use support::registry;
use support::run::{max_difference, render};
use support::stats::summarize;

#[test]
fn summary_uses_nearest_rank() {
    let ms = |n: u64| Duration::from_millis(n);
    let samples: Vec<_> = (1..=100).rev().map(ms).collect();
    let t = summarize(&samples).unwrap();
    assert_eq!((t.median, t.p95, t.worst), (ms(50), ms(95), ms(100)));
    assert_eq!(t.frames, 100);
    assert!(summarize(&[]).is_none());
    let one = summarize(&[ms(7)]).unwrap();
    assert_eq!((one.median, one.p95, one.worst), (ms(7), ms(7), ms(7)));
}

#[test]
fn golden_image_round_trips() {
    let size = lumen_vector::Size::new(5, 3).unwrap();
    let mut image = support::run::Image::new(size);
    for (i, c) in image.coverage.iter_mut().enumerate() {
        *c = u8::try_from(i * 17).unwrap();
    }
    let (w, h, pixels) = golden::decode(&golden::encode(&image)).unwrap();
    assert_eq!((w, h, pixels), (5, 3, image.coverage.clone()));
    assert!(golden::decode(b"P6\n1 1\n255\n\0").is_none());
    assert!(golden::decode(b"P5\n2 2\n255\n\0").is_none());
}

#[test]
fn corpus_is_inside_the_block_after_clipping() {
    for case in cases().unwrap() {
        let (w, h) = (case.size.right(), case.size.bottom());
        for s in case.segments() {
            assert!(s.p0.y != s.p1.y, "{}: level segment", case.name);
            for p in [s.p0, s.p1] {
                assert!(
                    p.x.raw() >= 0 && p.x <= w && p.y.raw() >= 0 && p.y <= h,
                    "{}",
                    case.name
                );
            }
        }
    }
}

#[test]
fn corpus_has_the_bench_block_and_a_heavy_case() {
    let all = cases().unwrap();
    let bench = bench_size().unwrap();
    assert_eq!((bench.width(), bench.height()), (1600, 384));
    let heavy = all.iter().find(|c| c.name == "walk_dense").unwrap();
    assert!(heavy.segments().len() > 10_000);
    let mut names: Vec<_> = all.iter().map(|c| c.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), all.len(), "case names are unique");
}

#[test]
fn every_rasterizer_keeps_the_sink_contract_on_every_case() {
    for mut entry in registry::all() {
        for case in cases().unwrap() {
            let image = render(
                entry.rasterizer.as_mut(),
                case.size,
                &case.segments(),
                case.rule,
            )
            .unwrap_or_else(|e| panic!("{} on {}: {e}", entry.name, case.name));
            assert!(
                image.contract_held(),
                "{} on {}: {image:?}",
                entry.name,
                case.name
            );
        }
    }
}

#[test]
fn every_rasterizer_is_deterministic() {
    for mut entry in registry::all() {
        for case in cases().unwrap() {
            let segs = case.segments();
            let a = render(entry.rasterizer.as_mut(), case.size, &segs, case.rule).unwrap();
            let b = render(entry.rasterizer.as_mut(), case.size, &segs, case.rule).unwrap();
            assert_eq!(a.coverage, b.coverage, "{} on {}", entry.name, case.name);
        }
    }
}

#[test]
fn scratch_bound_is_monotone_and_never_overflows() {
    let size = bench_size().unwrap();
    for entry in registry::all() {
        let r: &dyn Rasterizer = entry.rasterizer.as_ref();
        let mut last = 0;
        for n in [
            0u64,
            1,
            10,
            1_000,
            100_000,
            10_000_000,
            u64::MAX / 2,
            u64::MAX,
        ] {
            let b = r.scratch_bytes(size, n);
            assert!(b >= last, "{}: bound fell at {n} segments", entry.name);
            last = b;
        }
    }
}

#[test]
fn bounded_random_polygons_keep_the_contract_for_both_rules() {
    let size = lumen_vector::Size::new(96, 48).unwrap();
    for mut entry in registry::all() {
        let mut rng = Lcg::new(7);
        for n in [3u32, 4, 5, 8, 20, 60, 200] {
            for step in [2u32, 10, 60] {
                for rule in [FillRule::NonZero, FillRule::EvenOdd] {
                    let path = random_polygon(&mut rng, size, n, step);
                    let mut flat = Vec::new();
                    lumen_vector::flatten::flatten_fill(
                        &path,
                        lumen_vector::flatten::DEFAULT_TOLERANCE,
                        &mut flat,
                    );
                    let mut segs = Vec::new();
                    lumen_vector::clip::clip(size, &flat, &mut segs);
                    let image = render(entry.rasterizer.as_mut(), size, &segs, rule).unwrap();
                    assert!(image.contract_held(), "{} n={n} step={step}", entry.name);
                }
            }
        }
    }
}

#[test]
fn rasterizers_agree_with_each_other_within_one_step() {
    let mut all = registry::all();
    // The stub ignores geometry; only real rasterizers are compared.
    all.retain(|e| e.name != "whole");
    for case in cases().unwrap() {
        let segs = case.segments();
        let mut images = Vec::new();
        for entry in &mut all {
            images.push((
                entry.name,
                render(entry.rasterizer.as_mut(), case.size, &segs, case.rule).unwrap(),
            ));
        }
        for pair in images.windows(2) {
            let d = max_difference(&pair[0].1, &pair[1].1).unwrap();
            assert!(
                // Each is within one step of exact, so two can be two apart.
                d <= 2 * golden::TOLERANCE,
                "{} vs {} on {}: {d}",
                pair[0].0,
                pair[1].0,
                case.name
            );
        }
    }
}

#[test]
fn every_rasterizer_matches_the_goldens() {
    let mut all = registry::all();
    all.retain(|e| e.name != "whole");
    for entry in &mut all {
        for case in cases().unwrap() {
            let image = render(
                entry.rasterizer.as_mut(),
                case.size,
                &case.segments(),
                case.rule,
            )
            .unwrap();
            assert_eq!(
                golden::compare(case.name, &image),
                Verdict::Match,
                "{} on {}",
                entry.name,
                case.name
            );
        }
    }
}

/// A rasterizer that breaks the sink contract in one chosen way.
enum Fault {
    PastRight,
    PastBottom,
    SamePixelTwice,
}

struct Bad(Fault);

impl Rasterizer for Bad {
    fn scratch_bytes(&self, _size: lumen_vector::Size, _segments: u64) -> u64 {
        0
    }

    fn fill(
        &mut self,
        size: lumen_vector::Size,
        _segments: &[lumen_vector::Segment],
        _rule: FillRule,
        sink: &mut dyn lumen_vector::CoverageSink,
    ) -> Result<(), lumen_vector::RasterError> {
        let w = size.width();
        match self.0 {
            Fault::PastRight => sink.span(0, w - 1, &[255, 255]),
            Fault::PastBottom => sink.span(size.height(), 0, &[255]),
            Fault::SamePixelTwice => {
                sink.span(1, 2, &[255, 255]);
                sink.span(1, 3, &[255]);
            }
        }
        Ok(())
    }
}

fn run_bad(fault: Fault) -> support::run::Image {
    let size = lumen_vector::Size::new(8, 4).unwrap();
    render(&mut Bad(fault), size, &[], FillRule::NonZero).unwrap()
}

#[test]
fn a_span_past_the_right_edge_breaks_the_contract() {
    let image = run_bad(Fault::PastRight);
    assert!(!image.contract_held());
    assert_eq!((image.out_of_bounds, image.repeated), (1, 0));
    assert!(image.coverage.iter().all(|c| *c == 0), "nothing is written");
}

#[test]
fn a_span_past_the_bottom_breaks_the_contract() {
    let image = run_bad(Fault::PastBottom);
    assert!(!image.contract_held());
    assert_eq!((image.out_of_bounds, image.repeated), (1, 0));
}

#[test]
fn a_pixel_sent_twice_breaks_the_contract() {
    let image = run_bad(Fault::SamePixelTwice);
    assert!(!image.contract_held());
    assert_eq!((image.out_of_bounds, image.repeated), (0, 1));
}

#[test]
fn a_clean_fill_holds_the_contract() {
    let size = lumen_vector::Size::new(8, 4).unwrap();
    let image = render(&mut registry::Whole, size, &[], FillRule::NonZero).unwrap();
    assert!(image.contract_held());
    assert!(image.coverage.iter().all(|c| *c == 255));
}

/// FNV-1a over what a display list feeds a `Hash`: the same on every
/// platform and toolchain, unlike the standard hasher.
struct Fnv(u64);

impl std::hash::Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    fn write_usize(&mut self, n: usize) {
        self.write(&(n as u64).to_le_bytes());
    }
}

/// The pinned shape of each workload: name, ops, path elements, and a hash
/// of the whole list. A changed seed, pattern or size changes these, so the
/// sizing figures cannot drift silently: change them on purpose, with the
/// reasons for each limit re-checked.
const PINNED: [(&str, usize, usize, u64); 8] = [
    ("series_chart_48k", 9, 64_138, 0xaf0d_c689_dfd4_db13),
    ("series_chart_120k", 15, 140_138, 0x240f_86ac_e824_ab4e),
    ("scatter_8k", 8, 48_000, 0x8353_f374_1e11_2585),
    ("diagram_500", 5, 15_200, 0xe2d1_e148_6fc4_7c65),
    ("icons_400", 800, 8000, 0xa69b_0b05_66a4_ba25),
    ("map_lines", 360, 165_360, 0xd13a_b5ef_6288_0ac6),
    ("dashed_art", 31, 57_600, 0x9ef2_87f3_6a48_f7dd),
    ("heavy_strokes", 8, 15_247, 0x1e4b_7519_b808_262b),
];

fn workload_pin(list: &lumen_vector::DisplayList) -> (usize, usize, u64) {
    use std::hash::{Hash, Hasher};
    let elements = list.ops().iter().map(|op| op.path().elements().len()).sum();
    let mut h = Fnv(0xcbf2_9ce4_8422_2325);
    list.hash(&mut h);
    (list.ops().len(), elements, h.finish())
}

#[test]
fn the_workload_corpus_is_pinned() {
    let all = support::workload::workloads();
    assert_eq!(all.len(), PINNED.len());
    for (w, pin) in all.iter().zip(PINNED) {
        let (ops, elements, hash) = workload_pin(&w.list);
        assert_eq!((w.name, ops, elements, hash), pin, "{} changed", w.name);
    }
}

#[test]
fn the_workload_corpus_is_stable_and_its_bounds_hold() {
    use lumen_vector::Op;
    use lumen_vector::clip::clip;
    use lumen_vector::flatten::{DEFAULT_TOLERANCE, fill_segment_bound, flatten_fill};
    use lumen_vector::stroke::{stroke, stroke_segment_bound};
    use support::workload::workloads;

    let all = workloads();
    let again = workloads();
    assert_eq!(all.len(), 8);
    let mut names: Vec<_> = all.iter().map(|w| w.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), all.len(), "workload names are unique");
    for (a, b) in all.iter().zip(&again) {
        assert_eq!(a.list, b.list, "{} is the same every time", a.name);
        assert!(!a.list.ops().is_empty(), "{}", a.name);
        for op in a.list.ops() {
            let mut flat = Vec::new();
            let bound = match op {
                Op::Fill { path, .. } => {
                    flatten_fill(path, DEFAULT_TOLERANCE, &mut flat);
                    fill_segment_bound(path, DEFAULT_TOLERANCE)
                }
                Op::Stroke { path, style, .. } => {
                    stroke(path, style, DEFAULT_TOLERANCE, &mut flat);
                    stroke_segment_bound(path, style, DEFAULT_TOLERANCE)
                }
            };
            assert!(
                flat.len() as u64 <= bound,
                "{}: {} segments over bound {bound}",
                a.name,
                flat.len()
            );
            let mut clipped = Vec::new();
            clip(a.list.size(), &flat, &mut clipped);
            assert!(clipped.len() as u64 <= flat.len() as u64 * lumen_vector::clip::MAX_PIECES);
        }
    }
}
