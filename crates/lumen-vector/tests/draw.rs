//! The whole pipeline, list to pixels, through a deliberately simple test
//! rasterizer: one sample at each pixel centre, so coverage is 0 or 255. It is
//! not one of the real rasterizers; it checks the plumbing around them.

#![allow(clippy::many_single_char_names)]

use lumen_vector::geom::BadSize;
use lumen_vector::raster::RasterError;
use lumen_vector::sparse::Sparse;
use lumen_vector::{
    Cap, CoverageSink, DisplayList, FillRule, Fx, Join, Op, Paint, Path, PixelRect, Point,
    Prepared, Rasterizer, Rgba8, Scratch, Segment, Size, StrokeStyle, Surface, draw,
};

type R = Result<(), Box<dyn std::error::Error>>;

struct CentreSampler;

impl CentreSampler {
    fn winding(segments: &[Segment], x: i64, y: i64) -> i32 {
        // Pixel centre in raw units, and crossings of a ray to its left.
        let (cx, cy) = (x * 256 + 128, y * 256 + 128);
        segments
            .iter()
            .map(|s| {
                let (x0, y0) = (i64::from(s.p0.x.raw()), i64::from(s.p0.y.raw()));
                let (x1, y1) = (i64::from(s.p1.x.raw()), i64::from(s.p1.y.raw()));
                if (y0 <= cy) == (y1 <= cy) {
                    return 0;
                }
                // x of the crossing, compared without division.
                let lhs = (x0 - cx) * (y1 - y0) + (cy - y0) * (x1 - x0);
                let left = if y1 > y0 { lhs < 0 } else { lhs > 0 };
                if !left {
                    0
                } else if y1 > y0 {
                    1
                } else {
                    -1
                }
            })
            .sum()
    }
}

impl Rasterizer for CentreSampler {
    fn scratch_bytes(&self, size: Size, _segments: u64) -> u64 {
        u64::from(size.width())
    }

    fn fill(
        &mut self,
        size: Size,
        segments: &[Segment],
        rule: FillRule,
        sink: &mut dyn CoverageSink,
    ) -> Result<(), RasterError> {
        for s in segments {
            for p in [s.p0, s.p1] {
                if p.x < Fx::ZERO || p.x > size.right() || p.y < Fx::ZERO || p.y > size.bottom() {
                    return Err(RasterError::BadInput);
                }
            }
        }
        let mut row = vec![0_u8; usize::try_from(size.width()).map_err(|_| RasterError::BadInput)?];
        for y in 0..size.height() {
            for (x, c) in row.iter_mut().enumerate() {
                let x = i64::try_from(x).map_err(|_| RasterError::BadInput)?;
                let w = Self::winding(segments, x, i64::from(y));
                let inside = match rule {
                    FillRule::NonZero => w != 0,
                    FillRule::EvenOdd => w % 2 != 0,
                };
                *c = if inside { 255 } else { 0 };
            }
            sink.span(y, 0, &row);
        }
        Ok(())
    }
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> Path {
    let mut p = Path::new();
    p.rect(
        Fx::from_px(x),
        Fx::from_px(y),
        Fx::from_px(w),
        Fx::from_px(h),
    );
    p
}

fn red() -> Paint {
    Paint::Solid(Rgba8::new(255, 0, 0, 255))
}

fn painted(s: &Surface) -> Vec<(u32, u32)> {
    let size = s.size();
    (0..size.height())
        .flat_map(|y| (0..size.width()).map(move |x| (x, y)))
        .filter(|&(x, y)| s.pixel(x, y).is_some_and(|p| p[3] != 0))
        .collect()
}

fn render(list: &DisplayList) -> Result<(Surface, PixelRect), RasterError> {
    let mut surface = Surface::new(list.size());
    let damage = draw(
        list,
        Fx::from_raw(64),
        &mut CentreSampler,
        &mut surface,
        &mut Scratch::default(),
    )?;
    Ok((surface, damage))
}

#[test]
fn a_filled_rect_paints_its_pixels_and_reports_them_as_damage() -> R {
    let list = DisplayList::new(
        Size::new(8, 6)?,
        vec![Op::Fill {
            path: rect(2, 1, 3, 2),
            rule: FillRule::NonZero,
            paint: red(),
        }],
    );
    let (surface, damage) = render(&list)?;
    assert_eq!(
        painted(&surface),
        vec![(2, 1), (3, 1), (4, 1), (2, 2), (3, 2), (4, 2)]
    );
    assert_eq!(
        damage,
        PixelRect {
            x0: 2,
            y0: 1,
            x1: 5,
            y1: 3
        }
    );
    assert_eq!(surface.pixel(3, 2), Some([255, 0, 0, 255]));
    Ok(())
}

#[test]
fn the_block_clips_a_shape_that_overhangs_every_side() -> R {
    let list = DisplayList::new(
        Size::new(4, 3)?,
        vec![Op::Fill {
            path: rect(-100, -100, 1000, 1000),
            rule: FillRule::NonZero,
            paint: red(),
        }],
    );
    let (surface, damage) = render(&list)?;
    assert_eq!(painted(&surface).len(), 12);
    assert_eq!(damage, Size::new(4, 3)?.rect());
    Ok(())
}

#[test]
fn even_odd_leaves_the_hole_and_non_zero_fills_it() -> R {
    let mut ring = rect(0, 0, 6, 6);
    // The inner square the same way round, so non-zero fills it.
    ring.rect(
        Fx::from_px(2),
        Fx::from_px(2),
        Fx::from_px(2),
        Fx::from_px(2),
    );
    for (rule, hole) in [(FillRule::EvenOdd, true), (FillRule::NonZero, false)] {
        let list = DisplayList::new(
            Size::new(6, 6)?,
            vec![Op::Fill {
                path: ring.clone(),
                rule,
                paint: red(),
            }],
        );
        let (surface, _) = render(&list)?;
        assert_eq!(
            surface.pixel(2, 2).is_some_and(|p| p[3] == 0),
            hole,
            "{rule:?}"
        );
        assert_eq!(surface.pixel(0, 0).map(|p| p[3]), Some(255));
    }
    Ok(())
}

#[test]
fn a_stroke_draws_its_line_and_later_ops_paint_over_earlier_ones()
-> Result<(), Box<dyn std::error::Error>> {
    let mut line = Path::new();
    line.move_to(Point::px(0, 3));
    line.line_to(Point::px(10, 3));
    let style = StrokeStyle::new(Fx::from_px(2), Join::Miter, Fx::from_px(10), Cap::Butt)?;
    let blue = Paint::Solid(Rgba8::new(0, 0, 255, 255));
    let list = DisplayList::new(
        Size::new(10, 6)?,
        vec![
            Op::Fill {
                path: rect(0, 0, 10, 6),
                rule: FillRule::NonZero,
                paint: red(),
            },
            Op::Stroke {
                path: line,
                style,
                paint: blue,
            },
        ],
    );
    let (surface, _) = render(&list)?;
    assert_eq!(surface.pixel(5, 2), Some([0, 0, 255, 255]));
    assert_eq!(surface.pixel(5, 3), Some([0, 0, 255, 255]));
    assert_eq!(surface.pixel(5, 1), Some([255, 0, 0, 255]));
    assert_eq!(surface.pixel(5, 4), Some([255, 0, 0, 255]));
    Ok(())
}

#[test]
fn a_surface_of_another_size_is_refused() -> Result<(), BadSize> {
    let list = DisplayList::new(Size::new(4, 4)?, Vec::new());
    let mut wrong = Surface::new(Size::new(5, 4)?);
    let result = draw(
        &list,
        Fx::from_raw(64),
        &mut CentreSampler,
        &mut wrong,
        &mut Scratch::default(),
    );
    assert_eq!(result, Err(RasterError::BadInput));
    Ok(())
}

#[test]
fn a_kept_list_redraws_at_a_new_size() -> Result<(), Box<dyn std::error::Error>> {
    let list = DisplayList::new(
        Size::new(4, 4)?,
        vec![Op::Fill {
            path: rect(1, 1, 6, 1),
            rule: FillRule::NonZero,
            paint: red(),
        }],
    );
    let (small, _) = render(&list)?;
    let (big, _) = render(&list.resized(Size::new(8, 4)?))?;
    assert_eq!(painted(&small).len(), 3);
    assert_eq!(painted(&big).len(), 6);
    Ok(())
}

/// A small deterministic generator, so the shapes are the same every run.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, n: i32) -> i32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let n = u64::try_from(n).unwrap_or(1).max(1);
        i32::try_from((self.0 >> 33) % n).unwrap_or(0)
    }
}

/// Random fills and strokes that reach past every side of a 24 x 16 block.
fn random_list(rng: &mut Lcg) -> Result<DisplayList, Box<dyn std::error::Error>> {
    let mut ops = Vec::new();
    for _ in 0..4 {
        let mut path = Path::new();
        let n = 3 + rng.next(5);
        let pt = |rng: &mut Lcg| {
            Point::new(
                Fx::from_raw(rng.next(40 * 256) - 8 * 256),
                Fx::from_raw(rng.next(32 * 256) - 8 * 256),
            )
        };
        path.move_to(pt(rng));
        for _ in 0..n {
            match rng.next(3) {
                0 => path.line_to(pt(rng)),
                1 => path.quad_to(pt(rng), pt(rng)),
                _ => path.cubic_to(pt(rng), pt(rng), pt(rng)),
            }
        }
        path.close();
        let paint = Paint::Solid(Rgba8::new(
            u8::try_from(rng.next(256))?,
            u8::try_from(rng.next(256))?,
            0,
            u8::try_from(100 + rng.next(156))?,
        ));
        ops.push(if rng.next(3) == 0 {
            let style = StrokeStyle::new(
                Fx::from_raw(64 + rng.next(4 * 256)),
                Join::Miter,
                Fx::from_px(10),
                Cap::Square,
            )?;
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
    Ok(DisplayList::new(Size::new(24, 16)?, ops))
}

#[test]
fn drawing_in_bands_paints_exactly_what_drawing_the_block_paints() -> R {
    let mut rng = Lcg(7);
    let tol = Fx::from_raw(64);
    for case in 0..60 {
        let list = random_list(&mut rng)?;
        let (whole, whole_damage) = render(&list)?;
        let mut prepared = Prepared::default();
        prepared.prepare(&list, tol);
        for height in [1, 2, 3, 5, 7, 16] {
            let mut banded = Surface::new(list.size());
            let mut damage = PixelRect::default();
            let mut y = 0;
            while y < 16 {
                let end = (y + height).min(16);
                damage =
                    damage.union(prepared.draw_rows(y..end, &mut CentreSampler, &mut banded)?);
                y = end;
            }
            assert_eq!(banded, whole, "case {case}, bands of {height}");
            assert_eq!(damage, whole_damage, "case {case}, bands of {height}");
        }
    }
    Ok(())
}

#[test]
fn a_band_paints_only_its_own_rows() -> R {
    let list = DisplayList::new(
        Size::new(6, 6)?,
        vec![Op::Fill {
            path: rect(0, 0, 6, 6),
            rule: FillRule::NonZero,
            paint: red(),
        }],
    );
    let mut prepared = Prepared::default();
    prepared.prepare(&list, Fx::from_raw(64));
    let mut surface = Surface::new(list.size());
    let damage = prepared.draw_rows(2..4, &mut CentreSampler, &mut surface)?;
    let rows: Vec<u32> = painted(&surface).iter().map(|&(_, y)| y).collect();
    assert_eq!(rows, vec![2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3]);
    assert_eq!(
        damage,
        PixelRect {
            x0: 0,
            y0: 2,
            x1: 6,
            y1: 4
        }
    );
    Ok(())
}

#[test]
fn bands_outside_the_block_or_unprepared_are_refused() -> R {
    let list = DisplayList::new(Size::new(4, 4)?, Vec::new());
    let mut surface = Surface::new(list.size());
    let mut prepared = Prepared::default();
    assert_eq!(
        prepared.draw_rows(0..1, &mut CentreSampler, &mut surface),
        Err(RasterError::BadInput)
    );
    prepared.prepare(&list, Fx::from_raw(64));
    assert_eq!(
        prepared.draw_rows(0..5, &mut CentreSampler, &mut surface),
        Err(RasterError::BadInput)
    );
    assert_eq!(
        prepared.draw_rows(
            std::ops::Range { start: 3, end: 2 },
            &mut CentreSampler,
            &mut surface
        ),
        Err(RasterError::BadInput)
    );
    assert_eq!(
        prepared.draw_rows(2..2, &mut CentreSampler, &mut surface),
        Ok(PixelRect::default())
    );
    let mut other = Surface::new(Size::new(5, 4)?);
    assert_eq!(
        prepared.draw_rows(0..1, &mut CentreSampler, &mut other),
        Err(RasterError::BadInput)
    );
    Ok(())
}

/// The same check with the sparse rasterizer, whose coverage is the exact area
/// (fractional at every edge), through the default `fill_rows`.
#[test]
fn drawing_in_bands_with_an_area_rasterizer_paints_exactly_what_the_block_paints() -> R {
    let mut rng = Lcg(11);
    let tol = Fx::from_raw(64);
    for case in 0..40 {
        let list = random_list(&mut rng)?;
        let mut whole = Surface::new(list.size());
        let whole_damage = draw(
            &list,
            tol,
            &mut Sparse::new(),
            &mut whole,
            &mut Scratch::default(),
        )?;
        let mut prepared = Prepared::default();
        prepared.prepare(&list, tol);
        for height in [1, 3, 5, 16] {
            let mut banded = Surface::new(list.size());
            let mut damage = PixelRect::default();
            let mut y = 0;
            while y < 16 {
                let end = (y + height).min(16);
                damage =
                    damage.union(prepared.draw_rows(y..end, &mut Sparse::new(), &mut banded)?);
                y = end;
            }
            assert_eq!(banded, whole, "case {case}, bands of {height}");
            assert_eq!(damage, whole_damage, "case {case}, bands of {height}");
        }
        // Edges are fractional, so the check is not only of 0 and 255.
        assert!(
            whole.data().iter().any(|&b| b != 0 && b != 255),
            "case {case}"
        );
    }
    Ok(())
}

/// A rasterizer whose `fill_rows` ignores the window and fills every row.
struct IgnoresWindow;

impl Rasterizer for IgnoresWindow {
    fn scratch_bytes(&self, size: Size, segments: u64) -> u64 {
        CentreSampler.scratch_bytes(size, segments)
    }

    fn fill(
        &mut self,
        size: Size,
        segments: &[Segment],
        rule: FillRule,
        sink: &mut dyn CoverageSink,
    ) -> Result<(), RasterError> {
        CentreSampler.fill(size, segments, rule, sink)
    }

    fn fill_rows(
        &mut self,
        size: Size,
        segments: &[Segment],
        rule: FillRule,
        _rows: std::ops::Range<u32>,
        sink: &mut dyn CoverageSink,
    ) -> Result<(), RasterError> {
        CentreSampler.fill(size, segments, rule, sink)
    }
}

#[test]
fn a_band_is_painted_alone_even_when_the_rasterizer_ignores_the_window() -> R {
    let list = DisplayList::new(
        Size::new(6, 6)?,
        vec![Op::Fill {
            path: rect(0, 0, 6, 6),
            rule: FillRule::NonZero,
            paint: red(),
        }],
    );
    let mut prepared = Prepared::default();
    prepared.prepare(&list, Fx::from_raw(64));
    let mut surface = Surface::new(list.size());
    let damage = prepared.draw_rows(2..4, &mut IgnoresWindow, &mut surface)?;
    let rows: Vec<u32> = painted(&surface).iter().map(|&(_, y)| y).collect();
    assert_eq!(rows, vec![2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3]);
    assert_eq!(
        damage,
        PixelRect {
            x0: 0,
            y0: 2,
            x1: 6,
            y1: 4
        }
    );
    Ok(())
}

/// The bound admission charges for `list`, from the counts it has: per op,
/// the segments before and after the clip.
fn admission_bound(list: &DisplayList, tol: Fx) -> Result<u64, Box<dyn std::error::Error>> {
    let (mut clipped, mut op_flat, mut op_clipped) = (0_u64, 0_u64, 0_u64);
    for op in list.ops() {
        let mut flat = Vec::new();
        match op {
            Op::Fill { path, .. } => {
                lumen_vector::flatten::flatten_fill(path, tol, &mut flat);
            }
            Op::Stroke { path, style, .. } => {
                lumen_vector::stroke::stroke(path, style, tol, &mut flat);
            }
        }
        let mut out = Vec::new();
        lumen_vector::clip::clip(list.size(), &flat, &mut out);
        clipped += u64::try_from(out.len())?;
        op_flat = op_flat.max(u64::try_from(flat.len())?);
        op_clipped = op_clipped.max(u64::try_from(out.len())?);
    }
    let ops = u64::try_from(list.ops().len())?;
    Ok(Prepared::bytes_bound(ops, clipped, op_flat, op_clipped))
}

/// Draws `list` in one-row bands and checks what `p` holds against the bound.
fn check_bound(p: &mut Prepared, list: &DisplayList, tol: Fx, what: &str) -> R {
    p.prepare(list, tol);
    let prepared = p.held_bytes();
    let mut banded = Surface::new(list.size());
    for y in 0..list.size().height() {
        p.draw_rows(y..y + 1, &mut CentreSampler, &mut banded)?;
    }
    assert_eq!(p.held_bytes(), prepared, "{what}: drawing allocated");
    let bound = admission_bound(list, tol)?;
    assert!(
        p.held_bytes() <= bound,
        "{what}: {} > {bound}",
        p.held_bytes()
    );
    Ok(())
}

#[test]
fn what_a_prepared_list_holds_is_within_the_bound_from_its_counts() -> R {
    let mut rng = Lcg(23);
    let tol = Fx::from_raw(64);
    let mut prepared = Prepared::default();
    for case in 0..40 {
        let list = random_list(&mut rng)?;
        // A fresh value, and one reused from the last list.
        check_bound(
            &mut Prepared::default(),
            &list,
            tol,
            &format!("case {case}, fresh"),
        )?;
        check_bound(&mut prepared, &list, tol, &format!("case {case}, reused"))?;
    }
    Ok(())
}

/// Lists of one or two segments, where a vector's first allocation is larger
/// than twice what it holds, drawn after a larger list was prepared but never
/// drawn, so the band buffer starts empty.
#[test]
fn a_tiny_list_after_a_larger_one_stays_within_the_bound() -> R {
    let tol = Fx::from_raw(64);
    let mut rng = Lcg(5);
    let large = random_list(&mut rng)?;
    let size = Size::new(24, 16)?;
    for (x, y, w, h) in [
        (2, 2, 4, 4),
        (-8, 2, 10, 4),
        (-8, 2, 4, 4),
        (20, -4, 10, 30),
        (-4, -4, 40, 30),
    ] {
        let list = DisplayList::new(
            size,
            vec![Op::Fill {
                path: rect(x, y, w, h),
                rule: FillRule::NonZero,
                paint: red(),
            }],
        );
        let what = format!("rect {x},{y} {w}x{h}");
        let mut reused = Prepared::default();
        reused.prepare(&large, tol);
        check_bound(&mut reused, &list, tol, &format!("{what}, reused"))?;
        check_bound(
            &mut Prepared::default(),
            &list,
            tol,
            &format!("{what}, fresh"),
        )?;
    }
    Ok(())
}
