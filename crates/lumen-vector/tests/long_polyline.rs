//! A long polyline with round joins and caps, the shape a map track or a long
//! chart series has: every join costs several segments, so the segment count
//! runs far past the point count. Admission must take such a line, place it by
//! its work, and the host must draw it without making the render path wait.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lumen_budget::{Claimant, Ledger, Resource};
use lumen_vector::admission::{Limits, Placement, admit};
use lumen_vector::host::{BlockId, Host, Place, Settings, View};
use lumen_vector::sparse::Sparse;
use lumen_vector::tile::{DEFAULT_SLICE_NANOS, Tiler, plan_bands};
use lumen_vector::{
    Cap, DisplayList, Fx, Join, Op, Paint, Path, Point, Rgba8, Scratch, Segment, Size, StrokeStyle,
    Surface, draw,
};

type R = Result<(), Box<dyn std::error::Error>>;

/// The most the render path may spend on one list: one frame.
const FRAME: Duration = Duration::from_millis(16);
/// Long enough for any outcome here; only reached on a failure.
const PATIENCE: Duration = Duration::from_secs(60);
/// The per-op segment cap before the limits were sized from the corpus.
const OLD_OP_SEGMENTS: u64 = 65_536;

struct Lcg(u64);

impl Lcg {
    fn below(&mut self, bound: u32) -> i32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        i32::try_from((self.0 >> 33) % u64::from(bound)).unwrap_or(0)
    }
}

/// How the points of a line are laid out.
#[derive(Clone, Copy)]
enum Shape {
    /// Each point anywhere in the block: the worst case, every segment long.
    Scribble,
    /// Each point a few pixels from the last, as a track or a series is.
    Track,
}

/// `n` pseudo-random points over `size`, stroked `width` pixels wide with round
/// joins and caps.
fn polyline(
    shape: Shape,
    n: usize,
    seed: u64,
    width: i32,
    size: Size,
) -> Result<DisplayList, Box<dyn std::error::Error>> {
    let mut rng = Lcg(seed);
    let (w, h) = (i32::try_from(size.width())?, i32::try_from(size.height())?);
    let mut at = (rng.below(size.width()), rng.below(size.height()));
    let mut path = Path::new();
    path.move_to(Point::px(at.0, at.1));
    for _ in 1..n {
        at = match shape {
            Shape::Scribble => (rng.below(size.width()), rng.below(size.height())),
            Shape::Track => (
                (at.0 + rng.below(25) - 12).clamp(0, w - 1),
                (at.1 + rng.below(25) - 12).clamp(0, h - 1),
            ),
        };
        path.line_to(Point::px(at.0, at.1));
    }
    let style = StrokeStyle::new(
        Fx::from_px(width),
        Join::Round,
        Fx::from_raw(1024),
        Cap::Round,
    )?;
    Ok(DisplayList::new(
        size,
        vec![Op::Stroke {
            path,
            style,
            paint: Paint::Solid(Rgba8::new(255, 0, 0, 255)),
        }],
    ))
}

#[test]
fn any_long_round_join_line_is_admitted_and_placed_by_its_work() -> R {
    let limits = Limits::proposed();
    let mut past_old_cap = 0;
    let mut tiled = 0;
    let mut rng = Lcg(99);
    for case in 0..48_u64 {
        let size = Size::new(
            u32::try_from(200 + rng.below(1400))?,
            u32::try_from(64 + rng.below(320))?,
        )?;
        // From a handful of points to well past a day's track. A scribble over
        // the whole block is the worst a line can be, and is kept to the size
        // the ticket asks for.
        // (A wide round stroke gives each join more segments still, so a
        // scribble is drawn up to 4 pixels wide.)
        let (shape, most, widest) = if case % 2 == 0 {
            (Shape::Track, 24_000, 8)
        } else {
            (Shape::Scribble, 12_000, 4)
        };
        let n = 2 + usize::try_from(rng.below(most))?;
        let width = 1 + rng.below(widest);
        let list = polyline(shape, n, case, width, size)?;
        let a = admit(&list, &Sparse::new(), &limits)
            .map_err(|e| format!("case {case}: {n} points, width {width}: {e:?}"))?;
        assert!(a.work <= limits.max_work, "case {case}: work {}", a.work);
        match a.placement {
            Placement::Inline => assert!(a.work <= limits.inline_work, "case {case}"),
            Placement::Tiled => {
                assert!(a.work > limits.inline_work, "case {case}");
                tiled += 1;
                // The worker's slices are the render path's guarantee: the
                // banding must be one the host will accept.
                plan_bands(
                    size.height(),
                    DEFAULT_SLICE_NANOS,
                    limits.max_work,
                    |rows| a.band_work(rows),
                    |rows| a.banded_work(rows),
                )
                .map_err(|e| format!("case {case}: {n} points: {e:?}"))?;
            }
        }
        if a.segments > OLD_OP_SEGMENTS {
            past_old_cap += 1;
        }
    }
    // The cases must really cover what the old cap refused, and both places.
    assert!(
        past_old_cap >= 10,
        "only {past_old_cap} cases past the old cap"
    );
    assert!(tiled >= 4, "only {tiled} cases drawn in bands");
    Ok(())
}

#[test]
fn twelve_thousand_points_are_drawn_in_bands_without_the_render_path_waiting() -> R {
    let size = Size::new(1600, 384)?;
    let list = polyline(Shape::Scribble, 12_000, 2, 3, size)?;
    let limits = Limits::proposed();
    let a = admit(&list, &Sparse::new(), &limits).map_err(|e| format!("{e:?}"))?;
    assert!(
        a.segments > OLD_OP_SEGMENTS,
        "the case must be one the old cap refused"
    );
    assert_eq!(a.placement, Placement::Tiled);

    let ledger = Arc::new(Mutex::new(Ledger::new()));
    let mut host = Host::new(
        Tiler::with_ceiling(PATIENCE)?,
        Arc::clone(&ledger),
        Settings {
            limits,
            resource: Resource::DecodedImageBytes,
            plan: Box::new(|a, size| {
                Ok(match a.placement {
                    Placement::Inline => Place::Inline,
                    Placement::Tiled => Place::Tiled {
                        band_rows: plan_bands(
                            size.height(),
                            DEFAULT_SLICE_NANOS,
                            Limits::proposed().max_work,
                            |rows| a.band_work(rows),
                            |rows| a.banded_work(rows),
                        )?,
                    },
                })
            }),
            raster: Box::new(|| Box::new(Sparse::new())),
        },
    );

    // The render path's part is admission and the hand-over; the drawing is
    // the worker's. Best of five, so one scheduling hiccup does not fail it.
    let who = Claimant::Producer {
        id: 7,
        sealed: true,
    };
    let id: BlockId = 1;
    let mut best = Duration::MAX;
    for _ in 0..5 {
        let t = Instant::now();
        host.set(id, list.clone(), who);
        best = best.min(t.elapsed());
    }
    assert_eq!(host.view(id), Some(View::Pending));
    // Debug builds run the same code many times slower; the bound is for the
    // build a user runs.
    let bound = if cfg!(debug_assertions) {
        FRAME * 20
    } else {
        FRAME
    };
    assert!(best <= bound, "handing the list over took {best:?}");

    let t = Instant::now();
    while !host.poll().contains(&id) {
        assert!(t.elapsed() < PATIENCE, "the drawing never arrived");
        thread::sleep(Duration::from_millis(1));
    }
    let mut want = Surface::new(size);
    draw(
        &list,
        limits.tolerance,
        &mut Sparse::new(),
        &mut want,
        &mut Scratch::default(),
    )
    .map_err(|e| format!("{e:?}"))?;
    match host.view(id) {
        Some(View::Drawn { surface, .. }) => {
            assert_eq!(surface, &want, "bands differ from one draw");
        }
        other => panic!("{other:?}"),
    }
    Ok(())
}

/// How many of `list`'s segments (stroked or flattened, before the clip) meet
/// the rows `top..bottom`, by the test `draw_rows` hands a band its segments
/// with.
fn meeting(segments: &[Segment], top: u32, bottom: u32) -> u64 {
    let one = i64::from(lumen_vector::fixed::ONE_RAW);
    let (top, bottom) = (i64::from(top) * one, i64::from(bottom) * one);
    let n = segments.iter().filter(|s| {
        let (a, b) = (i64::from(s.p0.y.raw()), i64::from(s.p1.y.raw()));
        a.min(b) < bottom && a.max(b) > top
    });
    n.count() as u64
}

#[test]
fn the_reach_bound_holds_for_every_band_of_lines_and_curves() -> R {
    let tol = Limits::proposed().tolerance;
    let size = Size::new(300, 120)?;
    let mut rng = Lcg(5);
    for case in 0..12_u64 {
        // Lines, then the same points as curves, stroked and filled.
        let mut path = Path::new();
        path.move_to(Point::px(rng.below(300), rng.below(120)));
        for i in 0..600 {
            let p = |rng: &mut Lcg| Point::px(rng.below(300), rng.below(120));
            match (case + i) % 3 {
                0 => path.line_to(p(&mut rng)),
                1 => path.quad_to(p(&mut rng), p(&mut rng)),
                _ => path.cubic_to(p(&mut rng), p(&mut rng), p(&mut rng)),
            }
            if i % 150 == 149 {
                path.close();
                path.move_to(p(&mut rng));
            }
        }
        let style = StrokeStyle::new(
            Fx::from_px(1 + i32::try_from(case)? % 5),
            Join::Round,
            Fx::from_raw(1024),
            Cap::Round,
        )?;
        let paint = Paint::Solid(Rgba8::new(0, 0, 255, 255));
        for stroked in [true, false] {
            let op = if stroked {
                Op::Stroke {
                    path: path.clone(),
                    style,
                    paint,
                }
            } else {
                Op::Fill {
                    path: path.clone(),
                    rule: lumen_vector::FillRule::NonZero,
                    paint,
                }
            };
            let list = DisplayList::new(size, vec![op]);
            // Every list is put in bands, which is where the bound is kept.
            let limits = Limits {
                inline_work: 1,
                ..Limits::proposed()
            };
            let a = admit(&list, &Sparse::new(), &limits).map_err(|e| format!("{e:?}"))?;
            assert_eq!(a.placement, Placement::Tiled, "case {case}");
            let mut flat = Vec::new();
            if stroked {
                lumen_vector::stroke::stroke(&path, &style, tol, &mut flat);
            } else {
                lumen_vector::flatten::flatten_fill(&path, tol, &mut flat);
            }
            assert!(flat.len() as u64 <= a.segments, "case {case}");
            for rows in [1, 2, 3, 8, 17, 64, 119, 120] {
                let mut y = 0;
                while y < 120 {
                    let end = (y + rows).min(120);
                    let n = meeting(&flat, y, end);
                    assert!(
                        n <= a.reach(rows),
                        "case {case} stroked {stroked}: rows {y}..{end}: {n} meet it, bound {}",
                        a.reach(rows)
                    );
                    y = end;
                }
            }
            // And the bound is a real saving for a band a fraction of the block.
            assert!(a.reach(8) < a.segments, "case {case}: no better than all");
        }
    }
    Ok(())
}
