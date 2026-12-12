//! The dense rasterizer filling a band of rows: byte for byte the rows of a
//! whole-block fill, through the trait and through banded drawing.

// A test that cannot build its fixture fails, which is what expect says.
#![allow(clippy::expect_used)]
#![allow(clippy::many_single_char_names)]

use lumen_vector::clip::clip;
use lumen_vector::dense::Dense;
use lumen_vector::{
    Cap, CoverageSink, DisplayList, FillRule, Fx, Join, Op, Paint, Path, PixelRect, Point,
    Prepared, Rasterizer, Rgba8, Scratch, Segment, Size, StrokeStyle, Surface, draw,
};

/// Every span sent, in order.
#[derive(Default, PartialEq, Eq, Debug)]
struct Spans(Vec<(u32, u32, Vec<u8>)>);

impl CoverageSink for Spans {
    fn span(&mut self, y: u32, x: u32, coverage: &[u8]) {
        self.0.push((y, x, coverage.to_vec()));
    }
}

/// A deterministic generator, so the shapes are the same every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self, n: i32) -> i32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let n = u64::try_from(n).expect("positive").max(1);
        i32::try_from((self.0 >> 33) % n).expect("small")
    }

    fn pt(&mut self) -> Point {
        Point::new(
            Fx::from_raw(self.next(40 * 256) - 8 * 256),
            Fx::from_raw(self.next(32 * 256) - 8 * 256),
        )
    }
}

/// A self-intersecting outline reaching past every side of a 24 x 16 block,
/// clipped to it as the pipeline does.
fn clipped_outline(rng: &mut Rng, size: Size) -> Vec<Segment> {
    let n = usize::try_from(3 + rng.next(6)).expect("small");
    let pts: Vec<Point> = (0..n).map(|_| rng.pt()).collect();
    let segs: Vec<Segment> = pts
        .iter()
        .zip(pts.iter().cycle().skip(1))
        .map(|(&a, &b)| Segment::new(a, b))
        .collect();
    let mut out = Vec::new();
    clip(size, &segs, &mut out);
    out
}

/// The default `fill_rows` of the trait: the whole fill with other rows
/// dropped. Written out here so the override is checked against it.
fn whole_then_rows(
    size: Size,
    segs: &[Segment],
    rule: FillRule,
    rows: &std::ops::Range<u32>,
) -> Spans {
    let mut all = Spans::default();
    Dense::new().fill(size, segs, rule, &mut all).expect("fill");
    Spans(all.0.into_iter().filter(|s| rows.contains(&s.0)).collect())
}

#[test]
fn a_band_sends_exactly_the_spans_of_its_rows_in_a_whole_fill() {
    let size = Size::new(24, 16).expect("size");
    let mut rng = Rng(11);
    let mut d = Dense::new();
    for case in 0..80 {
        let segs = clipped_outline(&mut rng, size);
        let rule = if case % 2 == 0 {
            FillRule::NonZero
        } else {
            FillRule::EvenOdd
        };
        for height in [1, 2, 3, 5, 7, 16] {
            let mut y = 0;
            while y < 16 {
                let rows = y..(y + height).min(16);
                let mut band = Spans::default();
                d.fill_rows(size, &segs, rule, rows.clone(), &mut band)
                    .expect("fill");
                assert_eq!(
                    band,
                    whole_then_rows(size, &segs, rule, &rows),
                    "case {case}, rows {rows:?}"
                );
                y = rows.end;
            }
        }
    }
}

#[test]
fn rows_past_the_block_are_left_out_and_an_empty_band_sends_nothing() {
    let size = Size::new(24, 16).expect("size");
    let segs = clipped_outline(&mut Rng(5), size);
    let mut d = Dense::new();
    let mut past = Spans::default();
    d.fill_rows(size, &segs, FillRule::NonZero, 12..40, &mut past)
        .expect("fill");
    assert_eq!(
        past,
        whole_then_rows(size, &segs, FillRule::NonZero, &(12..16))
    );
    for rows in [16..20, 7..7, 30..40] {
        let mut none = Spans::default();
        d.fill_rows(size, &segs, FillRule::NonZero, rows, &mut none)
            .expect("fill");
        assert_eq!(none, Spans::default());
    }
}

#[test]
fn a_band_is_charged_for_its_own_rows_only() {
    let size = Size::new(3200, 768).expect("size");
    let d = Dense::new();
    // (width + 2) cells of 8 bytes and an 8-byte tile mask per band row, and
    // one byte per column, whatever the segment count.
    let band = 3202 * 32 * 8 + 32 * 8 + 3200;
    assert_eq!(d.scratch_bytes_rows(size, 0, 64..96), band);
    assert_eq!(d.scratch_bytes_rows(size, 1 << 40, 64..96), band);
    assert_eq!(
        d.scratch_bytes_rows(size, 9, 760..800),
        3202 * 8 * 8 + 8 * 8 + 3200
    );
    assert_eq!(
        d.scratch_bytes_rows(size, 9, 0..768),
        d.scratch_bytes(size, 9)
    );
}

fn random_list(rng: &mut Rng) -> DisplayList {
    let mut ops = Vec::new();
    for _ in 0..4 {
        let mut path = Path::new();
        path.move_to(rng.pt());
        for _ in 0..3 + rng.next(5) {
            match rng.next(3) {
                0 => path.line_to(rng.pt()),
                1 => {
                    let c = rng.pt();
                    path.quad_to(c, rng.pt());
                }
                _ => {
                    let (c1, c2) = (rng.pt(), rng.pt());
                    path.cubic_to(c1, c2, rng.pt());
                }
            }
        }
        path.close();
        let channel = |rng: &mut Rng, lo: i32| u8::try_from(lo + rng.next(256 - lo)).expect("byte");
        let paint = Paint::Solid(Rgba8::new(
            channel(rng, 0),
            channel(rng, 0),
            0,
            channel(rng, 100),
        ));
        ops.push(if rng.next(3) == 0 {
            let style = StrokeStyle::new(
                Fx::from_raw(64 + rng.next(4 * 256)),
                Join::Miter,
                Fx::from_px(10),
                Cap::Square,
            )
            .expect("style");
            Op::Stroke { path, style, paint }
        } else {
            let rule = if rng.next(2) == 0 {
                FillRule::NonZero
            } else {
                FillRule::EvenOdd
            };
            Op::Fill { path, rule, paint }
        });
    }
    DisplayList::new(Size::new(24, 16).expect("size"), ops)
}

#[test]
fn drawing_in_bands_paints_exactly_what_drawing_the_block_paints() {
    let mut rng = Rng(7);
    let tol = Fx::from_raw(64);
    let mut dense = Dense::new();
    for case in 0..60 {
        let list = random_list(&mut rng);
        let mut whole = Surface::new(list.size());
        let whole_damage =
            draw(&list, tol, &mut dense, &mut whole, &mut Scratch::default()).expect("draw");
        let mut prepared = Prepared::default();
        prepared.prepare(&list, tol);
        for height in [1, 2, 3, 5, 7, 16] {
            let mut banded = Surface::new(list.size());
            let mut damage = PixelRect::default();
            let mut y = 0;
            while y < 16 {
                let end = (y + height).min(16);
                damage = damage.union(
                    prepared
                        .draw_rows(y..end, &mut dense, &mut banded)
                        .expect("band"),
                );
                y = end;
            }
            assert_eq!(banded, whole, "case {case}, bands of {height}");
            assert_eq!(damage, whole_damage, "case {case}, bands of {height}");
        }
    }
}
