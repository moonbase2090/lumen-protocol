//! The per-block host: admission, the memory charge, in-place and tiled
//! draws, what to show meanwhile, and drawings for lists a block no longer
//! holds.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::many_single_char_names
)]

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lumen_budget::{Claimant, Ledger, Resource};
use lumen_vector::admission::{Limits, Refused, admit};
use lumen_vector::host::{Alt, BlockId, Host, Place, Plan, Settings, View};
use lumen_vector::raster::RasterError;
use lumen_vector::sparse::Sparse;
use lumen_vector::tile::{Abandon, Tiler, TooMuchWork};
use lumen_vector::{
    CoverageSink, DisplayList, FillRule, Fx, Op, Paint, Path, Point, Rasterizer, Rgba8, Scratch,
    Segment, Size, Surface, draw,
};

type R = Result<(), Box<dyn std::error::Error>>;

const RES: Resource = Resource::DecodedImageBytes;
const WHO: Claimant = Claimant::Producer {
    id: 7,
    sealed: true,
};
/// Long enough for any outcome here; only reached on a failure.
const PATIENCE: Duration = Duration::from_secs(20);

/// Two overlapping rectangles and a curved shape in a block of `w` x `h`, so
/// a drawing also shows the flattening.
fn list(w: u32, h: u32, shade: u8) -> Result<DisplayList, Box<dyn std::error::Error>> {
    let rect = |x: i32, y: i32, rw: i32, rh: i32, c: Rgba8| {
        let mut path = Path::new();
        path.rect(
            Fx::from_px(x),
            Fx::from_px(y),
            Fx::from_px(rw),
            Fx::from_px(rh),
        );
        Op::Fill {
            path,
            rule: FillRule::NonZero,
            paint: Paint::Solid(c),
        }
    };
    let mut curve = Path::new();
    curve.move_to(Point::px(4, 30));
    curve.cubic_to(Point::px(60, -20), Point::px(-20, -10), Point::px(44, 28));
    curve.quad_to(Point::px(20, 40), Point::px(4, 30));
    curve.close();
    Ok(DisplayList::new(
        Size::new(w, h)?,
        vec![
            rect(2, 1, 30, 9, Rgba8::new(shade, 40, 0, 255)),
            rect(10, 4, 30, 30, Rgba8::new(0, shade, 90, 160)),
            Op::Fill {
                path: curve,
                rule: FillRule::EvenOdd,
                paint: Paint::Solid(Rgba8::new(90, 0, shade, 200)),
            },
        ],
    ))
}

/// What [`draw`] paints for `list`: what a block's drawing must equal.
fn whole(list: &DisplayList) -> Surface {
    let mut s = Surface::new(list.size());
    draw(
        list,
        Limits::proposed().tolerance,
        &mut Sparse::new(),
        &mut s,
        &mut Scratch::default(),
    )
    .unwrap();
    s
}

/// The bytes admission charges for `list`.
fn bytes(list: &DisplayList) -> u64 {
    admit(list, &Sparse::new(), &Limits::proposed())
        .unwrap()
        .bytes
}

fn ledger() -> Arc<Mutex<Ledger>> {
    Arc::new(Mutex::new(Ledger::new()))
}

fn used(l: &Arc<Mutex<Ledger>>) -> u64 {
    l.lock().unwrap().used(RES)
}

/// What the producer [`WHO`] holds: the charge must be made in its name, or its
/// share of the budget is not enforced.
fn held_by_who(l: &Arc<Mutex<Ledger>>) -> u64 {
    l.lock().unwrap().used_by_producer(RES, 7)
}

fn plan(place: Place) -> Plan {
    Box::new(move |_, _| Ok(place))
}

const TILED: Place = Place::Tiled { band_rows: 3 };

/// A host with the proposed limits, the given plan and rasterizers, and a
/// ceiling no draw here reaches.
fn host(
    l: &Arc<Mutex<Ledger>>,
    plan: Plan,
    raster: lumen_vector::host::MakeRaster,
) -> Result<Host, Box<dyn std::error::Error>> {
    Ok(Host::new(
        Tiler::with_ceiling(PATIENCE)?,
        Arc::clone(l),
        Settings {
            limits: Limits::proposed(),
            resource: RES,
            plan,
            raster,
        },
    ))
}

fn sparse() -> lumen_vector::host::MakeRaster {
    Box::new(|| Box::new(Sparse::new()))
}

/// Poll until block `id` changes, up to [`PATIENCE`].
fn poll_until(host: &mut Host, id: BlockId) {
    let t = Instant::now();
    while !host.poll().contains(&id) {
        assert!(t.elapsed() < PATIENCE, "block {id} never changed");
        thread::sleep(Duration::from_millis(1));
    }
}

/// The sparse rasterizer, slowed by `delay` a fill. While a draw holds one,
/// `live` has one more count: the worker drops it with its job, after
/// reporting.
struct Slow {
    inner: Sparse,
    delay: Duration,
    _live: Arc<()>,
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
        thread::sleep(self.delay);
        self.inner.fill(size, segments, rule, sink)
    }
}

/// Rasterizers that take `delays[n]` a fill for the n-th list (the last delay
/// after that), each holding a count on the returned handle.
fn delays(delays: &'static [u64]) -> (lumen_vector::host::MakeRaster, Arc<()>) {
    let live = Arc::new(());
    let handle = Arc::clone(&live);
    let n = AtomicU32::new(0);
    let make = Box::new(move || {
        let i = n.fetch_add(1, Ordering::Relaxed) as usize;
        let ms = delays[i.min(delays.len() - 1)];
        Box::new(Slow {
            inner: Sparse::new(),
            delay: Duration::from_millis(ms),
            _live: Arc::clone(&live),
        }) as Box<dyn Rasterizer + Send>
    });
    (make, handle)
}

/// Wait until no draw holds a rasterizer from `handle`'s maker (the maker
/// itself holds one count).
fn no_draw_holds(handle: &Arc<()>) {
    let t = Instant::now();
    while Arc::strong_count(handle) > 2 {
        assert!(t.elapsed() < PATIENCE, "a draw still holds its rasterizer");
        thread::sleep(Duration::from_millis(1));
    }
}

fn drawn(host: &Host, id: BlockId) -> &Surface {
    match host.view(id) {
        Some(View::Drawn { surface, .. }) => surface,
        other => panic!("block {id}: {other:?}"),
    }
}

#[test]
fn a_list_drawn_in_place_is_shown_at_once_and_its_charge_is_given_back() -> R {
    let l = ledger();
    let mut h = host(&l, plan(Place::Inline), sparse())?;
    let a = list(48, 32, 200)?;
    h.set(1, a.clone(), WHO);
    assert_eq!(drawn(&h, 1), &whole(&a));
    assert_eq!(used(&l), bytes(&a));
    assert_eq!(h.poll(), Vec::<BlockId>::new());
    h.remove(1);
    assert!(h.view(1).is_none());
    assert_eq!(used(&l), 0);
    Ok(())
}

#[test]
fn a_tiled_list_is_pending_until_the_worker_is_done_and_then_drawn() -> R {
    let l = ledger();
    let mut h = host(&l, plan(TILED), sparse())?;
    let a = list(48, 32, 120)?;
    h.set(4, a.clone(), WHO);
    assert_eq!(h.view(4), Some(View::Pending));
    // The memory is held, in the producer's name, while the worker draws.
    assert_eq!(used(&l), bytes(&a));
    assert_eq!(held_by_who(&l), bytes(&a));
    poll_until(&mut h, 4);
    assert_eq!(drawn(&h, 4), &whole(&a));
    assert_eq!(used(&l), bytes(&a));
    h.remove(4);
    assert_eq!(used(&l), 0);
    Ok(())
}

#[test]
fn a_refused_list_shows_its_alternative_and_holds_nothing() -> R {
    let l = ledger();
    let mut h = Host::new(
        Tiler::with_ceiling(PATIENCE)?,
        Arc::clone(&l),
        Settings {
            limits: Limits {
                max_ops: 1,
                ..Limits::proposed()
            },
            resource: RES,
            plan: plan(Place::Inline),
            raster: sparse(),
        },
    );
    h.set(1, list(48, 32, 1)?, WHO);
    assert_eq!(
        h.view(1),
        Some(View::Alt(Alt::Refused(Refused::TooManyOps)))
    );
    assert_eq!(used(&l), 0);
    Ok(())
}

#[test]
fn a_list_the_ledger_has_no_room_for_shows_its_alternative() -> R {
    let l = ledger();
    let _rest = l
        .lock()
        .unwrap()
        .reserve(RES, Claimant::Local, RES.capacity() - 10)
        .expect("room for the rest");
    let before = used(&l);
    let mut h = host(&l, plan(Place::Inline), sparse())?;
    h.set(1, list(48, 32, 1)?, WHO);
    assert!(
        matches!(h.view(1), Some(View::Alt(Alt::Charge(_)))),
        "{:?}",
        h.view(1)
    );
    assert_eq!(used(&l), before);
    Ok(())
}

#[test]
fn a_banding_over_the_budget_is_refused_before_any_drawing() -> R {
    let l = ledger();
    let too_much = TooMuchWork {
        rows: 1,
        banded: 99,
    };
    let (make, handle) = delays(&[0]);
    let mut h = host(&l, Box::new(move |_, _| Err(too_much)), make)?;
    h.set(1, list(48, 32, 1)?, WHO);
    assert_eq!(h.view(1), Some(View::Alt(Alt::Banding(too_much))));
    assert_eq!(used(&l), 0);
    // Nothing was sent to the worker: no draw holds a rasterizer.
    assert_eq!(Arc::strong_count(&handle), 2);
    Ok(())
}

#[test]
fn the_plan_is_asked_with_the_admitted_costs_and_the_block_size() -> R {
    let l = ledger();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let p: Plan = Box::new(move |a, size| {
        log.lock().unwrap().push((a.bytes, size));
        Ok(Place::Inline)
    });
    let mut h = host(&l, p, sparse())?;
    let a = list(48, 32, 1)?;
    h.set(1, a.clone(), WHO);
    assert_eq!(*seen.lock().unwrap(), vec![(bytes(&a), a.size())]);
    Ok(())
}

#[test]
fn a_newer_list_replaces_a_pending_one_and_only_its_drawing_is_shown() -> R {
    let l = ledger();
    // The first list draws slowly; the second at full speed.
    let (make, handle) = delays(&[20, 0]);
    let mut h = host(&l, plan(TILED), make)?;
    let (a, b) = (list(48, 32, 10)?, list(48, 32, 250)?);
    assert_ne!(whole(&a), whole(&b));
    h.set(2, a, WHO);
    h.set(2, b.clone(), WHO);
    assert_eq!(h.view(2), Some(View::Pending));
    poll_until(&mut h, 2);
    assert_eq!(drawn(&h, 2), &whole(&b));
    no_draw_holds(&handle);
    assert_eq!(h.poll(), Vec::<BlockId>::new());
    assert_eq!(drawn(&h, 2), &whole(&b));
    // Only the second list's memory is held.
    assert_eq!(used(&l), bytes(&b));
    Ok(())
}

#[test]
fn a_drawing_finished_for_a_list_the_block_no_longer_holds_is_dropped() -> R {
    let l = ledger();
    // The first list finishes at once; the second takes a while.
    let (make, handle) = delays(&[0, 30]);
    let mut h = host(&l, plan(TILED), make)?;
    let (a, b) = (list(48, 32, 10)?, list(48, 32, 250)?);
    h.set(3, a, WHO);
    // The worker has reported the first list's drawing (it drops the
    // rasterizer after reporting) before anyone polls for it.
    no_draw_holds(&handle);
    h.set(3, b.clone(), WHO);
    // That drawing is for the old list: the block stays pending.
    assert!(!h.poll().contains(&3));
    assert_eq!(h.view(3), Some(View::Pending));
    poll_until(&mut h, 3);
    assert_eq!(drawn(&h, 3), &whole(&b));
    Ok(())
}

#[test]
fn removing_a_pending_block_gives_its_charge_back_and_it_never_reports() -> R {
    let l = ledger();
    let (make, handle) = delays(&[20]);
    let mut h = host(&l, plan(TILED), make)?;
    h.set(5, list(48, 32, 1)?, WHO);
    assert!(used(&l) > 0);
    h.remove(5);
    assert_eq!(used(&l), 0);
    assert!(h.view(5).is_none());
    no_draw_holds(&handle);
    assert_eq!(h.poll(), Vec::<BlockId>::new());
    assert!(h.view(5).is_none());
    Ok(())
}

#[test]
fn a_draw_past_the_ceiling_shows_the_alternative_and_gives_the_charge_back() -> R {
    let l = ledger();
    let (make, _handle) = delays(&[20]);
    let mut h = Host::new(
        Tiler::with_ceiling(Duration::from_millis(30))?,
        Arc::clone(&l),
        Settings {
            limits: Limits::proposed(),
            resource: RES,
            plan: plan(Place::Tiled { band_rows: 1 }),
            raster: make,
        },
    );
    h.set(6, list(48, 32, 1)?, WHO);
    poll_until(&mut h, 6);
    assert_eq!(h.view(6), Some(View::Alt(Alt::Abandoned(Abandon::Ceiling))));
    assert_eq!(used(&l), 0);
    Ok(())
}

#[test]
fn a_resize_redraws_the_same_ops_at_the_new_size_and_charges_afresh() -> R {
    let l = ledger();
    let mut h = host(&l, plan(Place::Inline), sparse())?;
    let a = list(48, 32, 90)?;
    h.set(1, a.clone(), WHO);
    assert_eq!(held_by_who(&l), bytes(&a));
    let bigger = Size::new(64, 40)?;
    h.resize(1, bigger);
    let b = DisplayList::new(bigger, a.ops().to_vec());
    assert_eq!(drawn(&h, 1), &whole(&b));
    assert_eq!(used(&l), bytes(&b));
    assert_eq!(held_by_who(&l), bytes(&b));
    // The same size again, and an unknown block, change nothing.
    h.resize(1, bigger);
    assert_eq!(used(&l), bytes(&b));
    h.resize(99, bigger);
    assert!(h.view(99).is_none());
    Ok(())
}

#[test]
fn blocks_are_kept_apart() -> R {
    let l = ledger();
    let mut h = host(&l, plan(TILED), sparse())?;
    let (a, b) = (list(48, 32, 10)?, list(40, 24, 250)?);
    h.set(1, a.clone(), WHO);
    h.set(2, b.clone(), WHO);
    let t = Instant::now();
    let mut seen = Vec::new();
    while seen.len() < 2 {
        assert!(t.elapsed() < PATIENCE);
        seen.extend(h.poll());
        thread::sleep(Duration::from_millis(1));
    }
    seen.sort_unstable();
    assert_eq!(seen, vec![1, 2]);
    assert_eq!(drawn(&h, 1), &whole(&a));
    assert_eq!(drawn(&h, 2), &whole(&b));
    assert_eq!(used(&l), bytes(&a) + bytes(&b));
    h.remove(1);
    assert_eq!(used(&l), bytes(&b));
    assert_eq!(drawn(&h, 2), &whole(&b));
    Ok(())
}

#[test]
fn a_replacement_is_charged_after_the_old_charge_is_given_back() -> R {
    let l = ledger();
    let (a, b) = (list(48, 32, 10)?, list(48, 32, 250)?);
    assert_eq!(bytes(&a), bytes(&b));
    // Room for one of the two lists, not both.
    let _rest = l
        .lock()
        .unwrap()
        .reserve(RES, Claimant::Local, RES.capacity() - bytes(&a) - 1)
        .expect("room for the rest");
    let before = used(&l);
    let mut h = host(&l, plan(Place::Inline), sparse())?;
    h.set(1, a, WHO);
    h.set(1, b.clone(), WHO);
    assert_eq!(drawn(&h, 1), &whole(&b));
    assert_eq!(used(&l), before + bytes(&b));
    Ok(())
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

fn refuses() -> lumen_vector::host::MakeRaster {
    Box::new(|| Box::new(Refuses))
}

#[test]
fn an_in_place_draw_the_rasterizer_refuses_shows_the_alternative() -> R {
    let l = ledger();
    let mut h = host(&l, plan(Place::Inline), refuses())?;
    h.set(1, list(48, 32, 1)?, WHO);
    assert_eq!(
        h.view(1),
        Some(View::Alt(Alt::Raster(RasterError::OutOfScratch)))
    );
    assert_eq!(used(&l), 0);
    Ok(())
}

#[test]
fn a_tiled_draw_the_rasterizer_refuses_is_abandoned_with_its_reason() -> R {
    let l = ledger();
    let mut h = host(&l, plan(TILED), refuses())?;
    h.set(1, list(48, 32, 1)?, WHO);
    poll_until(&mut h, 1);
    assert_eq!(
        h.view(1),
        Some(View::Alt(Alt::Abandoned(Abandon::Raster(
            RasterError::OutOfScratch
        ))))
    );
    assert_eq!(used(&l), 0);
    Ok(())
}

#[test]
fn a_resize_to_the_same_size_leaves_a_tiled_drawing_as_it_is() -> R {
    let l = ledger();
    let (make, handle) = delays(&[0]);
    let mut h = host(&l, plan(TILED), make)?;
    let a = list(48, 32, 60)?;
    h.set(1, a.clone(), WHO);
    poll_until(&mut h, 1);
    h.resize(1, a.size());
    // Not sent to the worker again: still drawn, and no draw is running.
    assert_eq!(drawn(&h, 1), &whole(&a));
    assert_eq!(Arc::strong_count(&handle), 2);
    no_draw_holds(&handle);
    assert_eq!(h.poll(), Vec::<BlockId>::new());
    assert_eq!(used(&l), bytes(&a));
    Ok(())
}
