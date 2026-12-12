//! Drawing a list off the render thread, a band of rows at a time.
//!
//! A list whose estimated work does not fit one frame is admitted as tiled:
//! it is drawn on a worker thread and shown when it is done, so the render
//! thread never waits for it. [`Tiler`] owns that worker. The render thread
//! [`submit`](Tiler::submit)s a [`Job`] and gets a [`Ticket`] back at once;
//! each frame it calls [`poll`](Tiler::poll), which never blocks, and shows a
//! finished surface when one arrives.
//!
//! Only lists that admission has accepted as tiled may be submitted. The
//! worker can stop a job between bands but not while it is preparing it, so
//! what bounds that stretch is admission's bound on the list, not this module.
//!
//! The worker prepares the list (flatten, stroke, clip) and then draws it with
//! [`Prepared::draw_rows`] one band at a time, so the result is the same,
//! pixel for pixel, as [`crate::draw`] on the whole block. Before the prepare,
//! after it and between bands it checks three things, so it never holds on to
//! a job for longer than one band, or the prepare, past the point it should
//! stop:
//!
//! - the job's [`Ticket`] has been dropped (a newer list replaced it, or the
//!   block went away): the job is dropped;
//! - the job has been drawing for longer than the total ceiling: it is
//!   abandoned, and the caller shows the list's alternative instead;
//! - the [`Tiler`] has been dropped: the worker stops.
//!
//! Jobs run one at a time, in the order they were submitted.
//!
//! How the render thread should use it:
//!
//! - Keep at most one live job a block: drop the older [`Ticket`] when a newer
//!   list replaces it. Queued jobs hold their list until the worker reaches
//!   them, and the queue is not bounded here.
//! - [`poll`](Tiler::poll) every frame until nothing is left: a finished
//!   outcome holds its whole surface until it is taken.
//! - Match each [`Outcome::id`] against the ticket it holds now, and drop an
//!   outcome for any other id. A job dropped after its last check still
//!   reports, so an outcome can arrive for a ticket that is already gone.
//!
//! [`pick_band_rows`] chooses the band height: the tallest band whose
//! estimated work fits one time slice, from admission's per-band bound.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use crate::draw::Prepared;
use crate::fixed::Fx;
use crate::geom::PixelRect;
use crate::list::DisplayList;
use crate::paint::Surface;
use crate::raster::{RasterError, Rasterizer};

/// How long one band should keep the worker, in nanoseconds of the reference
/// core: a quarter of a 16 ms frame, so a newer list waits at most this long
/// for the worker to notice it and the worker yields often.
pub const DEFAULT_SLICE_NANOS: u64 = 4_000_000;

/// The longest a tiled list may take to draw, from when the worker starts it.
/// Admission admits a list only if its estimated work is under this; a draw
/// that runs past it anyway is abandoned and its alternative shown.
pub const DEFAULT_CEILING: Duration = Duration::from_millis(250);

/// The tallest band of at most `height` rows whose work, by `band_work(rows)`,
/// fits in `slice_nanos`.
///
/// `band_work` must not decrease as `rows` grows (admission's per-band bound
/// does not). A band cannot be thinner than one row, so if even one row is
/// over the slice the answer is 1: the list is still drawn off the render
/// thread, a row at a time. A block of no rows gives 0.
#[must_use]
pub fn pick_band_rows(height: u32, slice_nanos: u64, band_work: impl Fn(u32) -> u64) -> u32 {
    if height == 0 {
        return 0;
    }
    if band_work(height) <= slice_nanos {
        return height;
    }
    // band_work(lo) fits (or lo is the 1-row floor); band_work(hi) does not.
    let (mut lo, mut hi) = (1, height);
    if band_work(1) > slice_nanos {
        return 1;
    }
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if band_work(mid) <= slice_nanos {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

/// The banding of a list would cost more than admission allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooMuchWork {
    /// The band height picked.
    pub rows: u32,
    /// The work of drawing the whole list in bands of that height.
    pub banded: u64,
}

impl std::fmt::Display for TooMuchWork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "drawing in bands of {} rows costs {} ns, over the most allowed",
            self.rows, self.banded
        )
    }
}

impl std::error::Error for TooMuchWork {}

/// The band height for a tiled list, checked against the whole draw's budget
/// before anything is drawn.
///
/// The height is [`pick_band_rows`] with `band_work`. Every band looks at all
/// the list's segments again, so a thin banding can cost more in all than the
/// list's own estimate; `banded_work(rows)` is that total (admission's
/// `banded_work`), and a banding over `max_work` is refused here rather than
/// abandoned at the ceiling after the worker has spent it.
///
/// # Errors
///
/// [`TooMuchWork`] when `banded_work` of the picked height is over `max_work`.
pub fn plan_bands(
    height: u32,
    slice_nanos: u64,
    max_work: u64,
    band_work: impl Fn(u32) -> u64,
    banded_work: impl Fn(u32) -> u64,
) -> Result<u32, TooMuchWork> {
    let rows = pick_band_rows(height, slice_nanos, band_work);
    let banded = banded_work(rows);
    if banded > max_work {
        return Err(TooMuchWork { rows, banded });
    }
    Ok(rows)
}

/// A list to draw off the render thread. The list must be one admission has
/// accepted (see the module docs).
pub struct Job {
    list: Arc<DisplayList>,
    tolerance: Fx,
    raster: Box<dyn Rasterizer + Send>,
    band_rows: u32,
}

impl Job {
    /// Draw `list` (owned, or shared with whoever keeps it for a redraw),
    /// flattened at `tolerance`, with `raster`, `band_rows` rows
    /// at a time (from [`pick_band_rows`]; 0 is taken as 1).
    #[must_use]
    pub fn new(
        list: impl Into<Arc<DisplayList>>,
        tolerance: Fx,
        raster: Box<dyn Rasterizer + Send>,
        band_rows: u32,
    ) -> Job {
        Job {
            list: list.into(),
            tolerance,
            raster,
            band_rows: band_rows.max(1),
        }
    }
}

/// Identifies a submitted job. Dropping it cancels the job: the worker skips
/// it if it has not started it, and otherwise stops at its next check. A job
/// that passed its last check before the drop still reports; match
/// [`Outcome::id`].
#[derive(Debug)]
pub struct Ticket {
    id: u64,
    cancel: Arc<AtomicBool>,
}

impl Ticket {
    /// The id its [`Outcome`] carries.
    #[must_use]
    pub const fn id(&self) -> u64 {
        self.id
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Why a job was not finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Abandon {
    /// It was still drawing when the total ceiling passed.
    Ceiling,
    /// The rasterizer refused it.
    Raster(RasterError),
}

/// What became of a job.
#[derive(Debug)]
pub enum Outcome {
    /// Drawn in full.
    Done {
        /// The job's [`Ticket::id`].
        id: u64,
        /// The block, as [`crate::draw`] would paint it.
        surface: Surface,
        /// The rectangle painted.
        damage: PixelRect,
        /// How many bands it was drawn in.
        bands: u32,
    },
    /// Not drawn; show the list's alternative.
    Abandoned {
        /// The job's [`Ticket::id`].
        id: u64,
        /// Why.
        reason: Abandon,
    },
}

impl Outcome {
    /// The job's [`Ticket::id`].
    #[must_use]
    pub const fn id(&self) -> u64 {
        match self {
            Outcome::Done { id, .. } | Outcome::Abandoned { id, .. } => *id,
        }
    }
}

struct Queued {
    id: u64,
    job: Job,
    cancel: Arc<AtomicBool>,
}

/// One worker thread that draws tiled lists.
pub struct Tiler {
    jobs: Option<Sender<Queued>>,
    outcomes: Receiver<Outcome>,
    shutdown: Arc<AtomicBool>,
    started: Arc<AtomicU64>,
    next_id: u64,
}

impl Tiler {
    /// A worker with the [`DEFAULT_CEILING`].
    ///
    /// # Errors
    ///
    /// The I/O error if the thread could not be started.
    pub fn new() -> std::io::Result<Tiler> {
        Tiler::with_ceiling(DEFAULT_CEILING)
    }

    /// A worker that abandons any job still drawing after `ceiling`.
    ///
    /// # Errors
    ///
    /// The I/O error if the thread could not be started.
    pub fn with_ceiling(ceiling: Duration) -> std::io::Result<Tiler> {
        let (jobs, queue) = mpsc::channel::<Queued>();
        let (report, outcomes) = mpsc::channel::<Outcome>();
        let shutdown = Arc::new(AtomicBool::new(false));
        let started = Arc::new(AtomicU64::new(0));
        let worker = Worker {
            queue,
            report,
            stop: Arc::clone(&shutdown),
            started: Arc::clone(&started),
            ceiling,
        };
        // Not joined: the worker owns everything it uses and stops itself on
        // the shutdown flag, so dropping the tiler never waits for it.
        thread::Builder::new()
            .name("vector-tiles".into())
            .spawn(move || worker.run())?;
        Ok(Tiler {
            jobs: Some(jobs),
            outcomes,
            shutdown,
            started,
            next_id: 0,
        })
    }

    /// Queue `job` and return at once. Keep the ticket while the result is
    /// wanted; drop it to cancel.
    pub fn submit(&mut self, job: Job) -> Ticket {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let cancel = Arc::new(AtomicBool::new(false));
        if let Some(jobs) = &self.jobs {
            // A send fails only if the worker has gone, and then no outcome
            // will ever come; the ticket still cancels cleanly.
            let _ = jobs.send(Queued {
                id,
                job,
                cancel: Arc::clone(&cancel),
            });
        }
        Ticket { id, cancel }
    }

    /// How many jobs the worker has started to prepare. A job cancelled before
    /// the worker reached it is skipped and not counted.
    #[must_use]
    pub fn started(&self) -> u64 {
        self.started.load(Ordering::Relaxed)
    }

    /// The next finished outcome, if one is ready. Never blocks: call it from
    /// the render thread.
    pub fn poll(&mut self) -> Option<Outcome> {
        self.outcomes.try_recv().ok()
    }

    /// The next outcome, waiting up to `timeout`. This blocks, so it is not for
    /// the render thread; it is for tests and for shutting down.
    pub fn wait(&mut self, timeout: Duration) -> Option<Outcome> {
        self.outcomes.recv_timeout(timeout).ok()
    }
}

impl Drop for Tiler {
    /// Never waits for the worker: it is told to stop, and does so at its next
    /// check, after which it drops what it holds and ends.
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        self.jobs = None;
    }
}

/// What the worker thread owns.
struct Worker {
    queue: Receiver<Queued>,
    report: Sender<Outcome>,
    stop: Arc<AtomicBool>,
    started: Arc<AtomicU64>,
    ceiling: Duration,
}

impl Worker {
    /// Jobs in order, a band at a time, until the queue closes or the tiler is
    /// dropped.
    fn run(self) {
        let Worker {
            queue,
            report,
            stop,
            started: count,
            ceiling,
        } = self;
        let mut prepared = Prepared::default();
        while let Ok(Queued {
            id,
            mut job,
            cancel,
        }) = queue.recv()
        {
            let quit = || stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed);
            if quit() {
                continue;
            }
            let started = Instant::now();
            count.fetch_add(1, Ordering::Relaxed);
            prepared.prepare(&job.list, job.tolerance);
            let size = job.list.size();
            let mut surface = Surface::new(size);
            let mut damage = PixelRect::default();
            let (mut top, mut bands) = (0u32, 0u32);
            let outcome = loop {
                if quit() {
                    break None;
                }
                if top >= size.height() {
                    break Some(Outcome::Done {
                        id,
                        surface,
                        damage,
                        bands,
                    });
                }
                if started.elapsed() > ceiling {
                    break Some(Outcome::Abandoned {
                        id,
                        reason: Abandon::Ceiling,
                    });
                }
                let end = top.saturating_add(job.band_rows).min(size.height());
                match prepared.draw_rows(top..end, job.raster.as_mut(), &mut surface) {
                    Ok(painted) => damage = damage.union(painted),
                    Err(e) => {
                        break Some(Outcome::Abandoned {
                            id,
                            reason: Abandon::Raster(e),
                        });
                    }
                }
                top = end;
                bands += 1;
            };
            if stop.load(Ordering::Relaxed) {
                return;
            }
            if let Some(outcome) = outcome
                && report.send(outcome).is_err()
            {
                return;
            }
        }
    }
}
