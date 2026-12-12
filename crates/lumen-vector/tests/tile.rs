//! The tiled drawing worker: results equal to a whole-block draw, a poll that
//! never waits, cancellation, the total ceiling and shutdown between bands,
//! and jobs taken in order.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use lumen_vector::raster::RasterError;
use lumen_vector::sparse::Sparse;
use lumen_vector::tile::{Abandon, Job, Outcome, Tiler, TooMuchWork, pick_band_rows, plan_bands};
use lumen_vector::{
    Cap, CoverageSink, DisplayList, FillRule, Fx, Join, Op, Paint, Path, Point, Rasterizer, Rgba8,
    Scratch, Segment, Size, StrokeStyle, Surface, draw,
};

type R = Result<(), Box<dyn std::error::Error>>;

const TOL: Fx = Fx::from_raw(64);
/// Long enough for any outcome in these tests; only reached on a failure.
const PATIENCE: Duration = Duration::from_secs(20);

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
                Join::Round,
                Fx::from_px(4),
                Cap::Round,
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

/// A list that covers the whole 24 x 16 block.
fn full_block() -> Result<DisplayList, Box<dyn std::error::Error>> {
    let mut path = Path::new();
    path.rect(Fx::ZERO, Fx::ZERO, Fx::from_px(24), Fx::from_px(16));
    Ok(DisplayList::new(
        Size::new(24, 16)?,
        vec![Op::Fill {
            path,
            rule: FillRule::NonZero,
            paint: Paint::Solid(Rgba8::new(10, 20, 30, 255)),
        }],
    ))
}

/// 2000 stroked curves in a 256 x 256 block: about a million segments, so
/// preparing it takes long enough (hundreds of milliseconds in a debug build)
/// to drop things while it runs.
fn heavy_list() -> Result<DisplayList, Box<dyn std::error::Error>> {
    let style = StrokeStyle::new(Fx::from_px(3), Join::Round, Fx::from_px(4), Cap::Round)?;
    let mut ops = Vec::new();
    for i in 0..2000 {
        let o = i % 200;
        let mut path = Path::new();
        path.move_to(Point::new(Fx::from_px(o), Fx::ZERO));
        path.cubic_to(
            Point::new(Fx::from_px(255), Fx::from_px(o)),
            Point::new(Fx::ZERO, Fx::from_px(255 - o)),
            Point::new(Fx::from_px(255 - o), Fx::from_px(255)),
        );
        ops.push(Op::Stroke {
            path,
            style,
            paint: Paint::Solid(Rgba8::new(1, 2, 3, 255)),
        });
    }
    Ok(DisplayList::new(Size::new(256, 256)?, ops))
}

/// Wait, up to [`PATIENCE`], for `done`.
fn wait_until(done: impl Fn() -> bool) {
    let t = Instant::now();
    while !done() {
        assert!(t.elapsed() < PATIENCE, "gave up waiting");
        thread::sleep(Duration::from_millis(1));
    }
}

/// The worker drops a job's rasterizer when it is done with the job, which
/// drops the [`Slow`]'s count and leaves only the test's.
fn job_dropped(fills: &Arc<AtomicU32>) -> bool {
    Arc::strong_count(fills) == 1
}

/// The sparse rasterizer, slowed by `delay` a fill and counting its fills.
struct Slow {
    inner: Sparse,
    delay: Duration,
    fills: Arc<AtomicU32>,
}

impl Slow {
    fn new(delay: Duration) -> (Slow, Arc<AtomicU32>) {
        let fills = Arc::new(AtomicU32::new(0));
        let slow = Slow {
            inner: Sparse::new(),
            delay,
            fills: Arc::clone(&fills),
        };
        (slow, fills)
    }
}

impl Rasterizer for Slow {
    fn scratch_bytes(&self, size: Size, segments: u64) -> u64 {
        self.inner.scratch_bytes(size, segments)
    }

    fn fill(
        &mut self,
        size: Size,
        segments: &[Segment],
        rule: FillRule,
        sink: &mut dyn CoverageSink,
    ) -> Result<(), RasterError> {
        self.fills.fetch_add(1, Ordering::Relaxed);
        thread::sleep(self.delay);
        self.inner.fill(size, segments, rule, sink)
    }
}

/// A rasterizer that refuses every fill.
struct Refuses;

impl Rasterizer for Refuses {
    fn scratch_bytes(&self, _size: Size, _segments: u64) -> u64 {
        0
    }

    fn fill(
        &mut self,
        _size: Size,
        _segments: &[Segment],
        _rule: FillRule,
        _sink: &mut dyn CoverageSink,
    ) -> Result<(), RasterError> {
        Err(RasterError::OutOfScratch)
    }
}

#[test]
fn the_tallest_band_that_fits_the_slice_is_picked() {
    let work = |rows: u32| 1_000 + 100 * u64::from(rows);
    assert_eq!(pick_band_rows(100, 3_000, work), 20);
    assert_eq!(pick_band_rows(100, 3_050, work), 20);
    assert_eq!(pick_band_rows(100, 3_100, work), 21);
    // The whole block fits: one band.
    assert_eq!(pick_band_rows(16, 3_000, work), 16);
    // Not even one row fits: a row at a time, never zero.
    assert_eq!(pick_band_rows(100, 500, work), 1);
    assert_eq!(pick_band_rows(0, 3_000, work), 0);
}

#[test]
fn the_picked_band_agrees_with_a_linear_search() {
    let mut rng = Lcg(3);
    for _ in 0..200 {
        let height = u32::try_from(1 + rng.next(400)).unwrap();
        let base = u64::try_from(rng.next(10_000)).unwrap();
        let per_row = u64::try_from(1 + rng.next(500)).unwrap();
        let slice = u64::try_from(rng.next(200_000)).unwrap();
        let work = |rows: u32| base + per_row * u64::from(rows) * u64::from(rows) / 4;
        let linear = (1..=height).rev().find(|&r| work(r) <= slice).unwrap_or(1);
        assert_eq!(
            pick_band_rows(height, slice, work),
            linear,
            "{height} {slice}"
        );
    }
}

#[test]
fn a_tiled_draw_paints_exactly_what_a_whole_draw_paints() -> R {
    let mut rng = Lcg(17);
    // A ceiling no draw here reaches, however loaded the machine.
    let mut tiler = Tiler::with_ceiling(PATIENCE)?;
    for case in 0..40 {
        let list = random_list(&mut rng)?;
        let mut whole = Surface::new(list.size());
        let want = draw(
            &list,
            TOL,
            &mut Sparse::new(),
            &mut whole,
            &mut Scratch::default(),
        )?;
        for rows in [1, 3, 7, 16, 100] {
            let ticket = tiler.submit(Job::new(list.clone(), TOL, Box::new(Sparse::new()), rows));
            match tiler.wait(PATIENCE) {
                Some(Outcome::Done {
                    id,
                    surface,
                    damage,
                    bands,
                }) => {
                    assert_eq!(id, ticket.id());
                    assert_eq!(surface, whole, "case {case}, bands of {rows}");
                    assert_eq!(damage, want, "case {case}, bands of {rows}");
                    assert_eq!(bands, 16_u32.div_ceil(rows.min(16)), "case {case}");
                }
                other => panic!("case {case}, bands of {rows}: {other:?}"),
            }
        }
    }
    Ok(())
}

#[test]
fn polling_never_waits_for_a_draw() -> R {
    // A ceiling the slow draw cannot reach, so it finishes.
    let mut tiler = Tiler::with_ceiling(PATIENCE)?;
    let (slow, fills) = Slow::new(Duration::from_millis(30));
    let _ticket = tiler.submit(Job::new(full_block()?, TOL, Box::new(slow), 1));
    // The draw takes about half a second; each poll returns at once.
    for _ in 0..5 {
        let t = Instant::now();
        assert!(tiler.poll().is_none());
        assert!(t.elapsed() < Duration::from_millis(20), "{:?}", t.elapsed());
    }
    assert!(
        fills.load(Ordering::Relaxed) < 16,
        "the draw was still running"
    );
    assert!(matches!(tiler.wait(PATIENCE), Some(Outcome::Done { .. })));
    Ok(())
}

#[test]
fn dropping_the_ticket_stops_the_job_and_reports_nothing() -> R {
    // A ceiling the draw cannot reach, so only the cancel can stop it.
    let mut tiler = Tiler::with_ceiling(PATIENCE)?;
    let (slow, fills) = Slow::new(Duration::from_millis(20));
    let first = tiler.submit(Job::new(full_block()?, TOL, Box::new(slow), 1));
    // Let it start, then replace it with another list.
    while fills.load(Ordering::Relaxed) == 0 {
        thread::sleep(Duration::from_millis(1));
    }
    drop(first);
    let second = tiler.submit(Job::new(full_block()?, TOL, Box::new(Sparse::new()), 4));
    match tiler.wait(PATIENCE) {
        Some(Outcome::Done { id, .. }) => assert_eq!(id, second.id()),
        other => panic!("{other:?}"),
    }
    // The first stopped within a band or two of the cancel, not after all 16.
    let drawn = fills.load(Ordering::Relaxed);
    assert!(drawn <= 2, "{drawn} bands drawn after cancel");
    assert!(tiler.poll().is_none());
    Ok(())
}

#[test]
fn a_job_not_started_when_cancelled_is_never_drawn() -> R {
    // A ceiling no draw here reaches, however loaded the machine.
    let mut tiler = Tiler::with_ceiling(PATIENCE)?;
    let (blocker, _) = Slow::new(Duration::from_millis(20));
    let keep = tiler.submit(Job::new(full_block()?, TOL, Box::new(blocker), 4));
    let (queued, fills) = Slow::new(Duration::ZERO);
    drop(tiler.submit(Job::new(full_block()?, TOL, Box::new(queued), 4)));
    assert!(matches!(tiler.wait(PATIENCE), Some(Outcome::Done { id, .. }) if id == keep.id()));
    // Give the worker time to reach the cancelled job.
    let last = tiler.submit(Job::new(full_block()?, TOL, Box::new(Sparse::new()), 16));
    assert!(matches!(tiler.wait(PATIENCE), Some(Outcome::Done { id, .. }) if id == last.id()));
    assert_eq!(fills.load(Ordering::Relaxed), 0);
    // Skipped from the queue, not prepared and then dropped.
    assert_eq!(tiler.started(), 2);
    Ok(())
}

#[test]
fn a_draw_past_the_ceiling_is_abandoned_at_the_next_band() -> R {
    let mut tiler = Tiler::with_ceiling(Duration::from_millis(60))?;
    let (slow, fills) = Slow::new(Duration::from_millis(20));
    let ticket = tiler.submit(Job::new(full_block()?, TOL, Box::new(slow), 1));
    match tiler.wait(PATIENCE) {
        Some(Outcome::Abandoned { id, reason }) => {
            assert_eq!(id, ticket.id());
            assert_eq!(reason, Abandon::Ceiling);
        }
        other => panic!("{other:?}"),
    }
    // Each band takes at least 20 ms, so by 60 ms at most three are done and
    // the check before the fourth or fifth stops it. A slow machine draws
    // fewer, never more.
    let drawn = fills.load(Ordering::Relaxed);
    assert!((1..=4).contains(&drawn), "{drawn} bands");
    Ok(())
}

#[test]
fn a_rasterizer_error_abandons_the_job() -> R {
    // A ceiling no draw here reaches, however loaded the machine.
    let mut tiler = Tiler::with_ceiling(PATIENCE)?;
    let ticket = tiler.submit(Job::new(full_block()?, TOL, Box::new(Refuses), 4));
    match tiler.wait(PATIENCE) {
        Some(Outcome::Abandoned { id, reason }) => {
            assert_eq!(id, ticket.id());
            assert_eq!(reason, Abandon::Raster(RasterError::OutOfScratch));
        }
        other => panic!("{other:?}"),
    }
    Ok(())
}

#[test]
fn jobs_finish_in_the_order_they_were_submitted() -> R {
    // A ceiling no draw here reaches, however loaded the machine.
    let mut tiler = Tiler::with_ceiling(PATIENCE)?;
    let mut rng = Lcg(5);
    let tickets: Vec<_> = (0..6)
        .map(|_| {
            let list = random_list(&mut rng).unwrap();
            tiler.submit(Job::new(list, TOL, Box::new(Sparse::new()), 5))
        })
        .collect();
    for ticket in &tickets {
        let outcome = tiler.wait(PATIENCE).expect("an outcome");
        assert_eq!(outcome.id(), ticket.id());
    }
    Ok(())
}

#[test]
fn dropping_the_tiler_stops_the_worker_at_the_next_band() -> R {
    // A ceiling the draw cannot reach, so only the drop can stop it.
    let mut tiler = Tiler::with_ceiling(PATIENCE)?;
    let (slow, fills) = Slow::new(Duration::from_millis(20));
    let _ticket = tiler.submit(Job::new(full_block()?, TOL, Box::new(slow), 1));
    while fills.load(Ordering::Relaxed) == 0 {
        thread::sleep(Duration::from_millis(1));
    }
    drop(tiler);
    wait_until(|| job_dropped(&fills));
    // It finishes the band it is in, and at most one more if the drop raced
    // the check between them; not the other 14.
    let drawn = fills.load(Ordering::Relaxed);
    assert!(drawn <= 2, "{drawn} bands drawn before the worker stopped");
    Ok(())
}

#[test]
fn dropping_the_tiler_while_a_list_is_prepared_does_not_wait_for_it() -> R {
    let mut tiler = Tiler::with_ceiling(PATIENCE)?;
    let (raster, fills) = Slow::new(Duration::ZERO);
    let ticket = tiler.submit(Job::new(heavy_list()?, TOL, Box::new(raster), 16));
    wait_until(|| tiler.started() == 1);
    let t = Instant::now();
    drop(ticket);
    drop(tiler);
    // The prepare has hundreds of milliseconds to go; the drop does not wait.
    assert!(t.elapsed() < Duration::from_millis(20), "{:?}", t.elapsed());
    // The worker stops after the prepare, before drawing anything.
    wait_until(|| job_dropped(&fills));
    assert_eq!(fills.load(Ordering::Relaxed), 0);
    Ok(())
}

#[test]
fn a_job_cancelled_while_it_is_prepared_draws_nothing_and_the_next_runs() -> R {
    let mut tiler = Tiler::with_ceiling(PATIENCE)?;
    let (raster, fills) = Slow::new(Duration::ZERO);
    let heavy = tiler.submit(Job::new(heavy_list()?, TOL, Box::new(raster), 16));
    wait_until(|| tiler.started() == 1);
    drop(heavy);
    let next = tiler.submit(Job::new(full_block()?, TOL, Box::new(Sparse::new()), 4));
    match tiler.wait(PATIENCE) {
        Some(Outcome::Done { id, .. }) => assert_eq!(id, next.id()),
        other => panic!("{other:?}"),
    }
    assert_eq!(fills.load(Ordering::Relaxed), 0);
    assert_eq!(tiler.started(), 2);
    assert!(tiler.poll().is_none());
    Ok(())
}

#[test]
fn a_banding_over_the_budget_is_refused_before_drawing() {
    // 1000 ns of setup a band plus 100 a row, over 64 rows.
    let band = |rows: u32| 1_000 + 100 * u64::from(rows);
    let banded = |rows: u32| u64::from(64_u32.div_ceil(rows)) * band(rows);
    // A 3000 ns slice picks 20-row bands: 4 bands of 3000 = 12000.
    assert_eq!(plan_bands(64, 3_000, 12_000, band, banded), Ok(20));
    assert_eq!(
        plan_bands(64, 3_000, 11_999, band, banded),
        Err(TooMuchWork {
            rows: 20,
            banded: 12_000
        })
    );
    // A slice too small for one row: 64 one-row bands of 1100 = 70400.
    assert_eq!(
        plan_bands(64, 500, 70_000, band, banded),
        Err(TooMuchWork {
            rows: 1,
            banded: 70_400
        })
    );
}
