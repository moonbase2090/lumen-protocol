//! What the terminal keeps for each vector block: admission, the memory
//! charge, where the list is drawn, and what to show meanwhile.
//!
//! The terminal gives [`Host`] a block's decoded [`DisplayList`] with
//! [`Host::set`] and asks what to show with [`Host::view`]. For each list the
//! host:
//!
//! 1. admits it whole ([`admit`]) against the [`Limits`], and refuses it whole
//!    if it is over any of them;
//! 2. charges the memory the draw can hold to the document's ledger before
//!    anything is allocated, and gives it back when the block's drawing is
//!    replaced or removed;
//! 3. asks the caller's [`Plan`] where to draw it: in place, now, when its work
//!    fits a frame, or on the [`Tiler`]'s worker in bands when it does not
//!    (a banding over the budget is refused here, before any drawing);
//! 4. on each [`Host::poll`], which never blocks, takes the worker's finished
//!    drawings and keeps each one only if it is for the list its block holds
//!    now.
//!
//! Until a block has a drawing, [`View::Pending`] or [`View::Alt`] tells the
//! terminal to show the list's alternative instead. A block has at most one
//! live job: a newer list, a resize or a removal cancels the older one.
//!
//! When a pending job is cancelled its charge goes back at once, but the worker
//! can still hold that job's memory until its next check (one band, or the
//! prepare): a brief over-commit of at most one admitted list. A resize copies
//! the block's ops for the new list while the old one is still held, also
//! uncounted and also bounded by admission.
//!
//! Nothing here parses bytes or touches the terminal: the terminal decodes the
//! block, owns the alternative text and paints the surface.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use lumen_budget::{Claimant, Ledger, Resource};

use crate::admission::{Admitted, ChargeError, Charged, Limits, Refused, admit};
use crate::draw::{Scratch, draw};
use crate::geom::{PixelRect, Size};
use crate::list::DisplayList;
use crate::paint::Surface;
use crate::raster::{RasterError, Rasterizer};
use crate::tile::{Abandon, Job, Outcome, Ticket, Tiler, TooMuchWork};

/// The terminal's name for a block.
pub type BlockId = u64;

/// Where an admitted list is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// On the render thread, now: its work fits a frame.
    Inline,
    /// On the worker, `band_rows` rows at a time.
    Tiled {
        /// The band height, from [`crate::tile::plan_bands`].
        band_rows: u32,
    },
}

/// Decides where an admitted list of a block of the given size is drawn, or
/// refuses a banding that would cost too much in all. The caller builds it from
/// admission's cost model ([`crate::tile::plan_bands`] for the band height).
pub type Plan = Box<dyn Fn(&Admitted, Size) -> Result<Place, TooMuchWork> + Send>;

/// Makes the rasterizer for one draw. Each list gets its own, since a tiled one
/// goes to the worker with it.
pub type MakeRaster = Box<dyn Fn() -> Box<dyn Rasterizer + Send> + Send>;

/// Why a block shows its alternative and not a drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alt {
    /// Admission refused the list.
    Refused(Refused),
    /// The ledger had no room for the draw's memory.
    Charge(ChargeError),
    /// Drawing it in bands would cost more than allowed.
    Banding(TooMuchWork),
    /// The rasterizer refused an in-place draw.
    Raster(RasterError),
    /// The worker gave up on it (the ceiling, or a rasterizer error).
    Abandoned(Abandon),
}

/// What to show for a block.
#[derive(Debug, PartialEq, Eq)]
pub enum View<'a> {
    /// Its drawing.
    Drawn {
        /// The block's pixels.
        surface: &'a Surface,
        /// The rectangle the drawing touched.
        damage: PixelRect,
    },
    /// The drawing is being made off the render thread: show the alternative
    /// until it is done.
    Pending,
    /// There will be no drawing: show the alternative.
    Alt(Alt),
}

/// The fixed settings of a host.
pub struct Settings {
    /// The limits every list is admitted against.
    pub limits: Limits,
    /// The ledger resource the draws' memory is charged to.
    pub resource: Resource,
    /// Where each admitted list is drawn.
    pub plan: Plan,
    /// The rasterizer for each draw.
    pub raster: MakeRaster,
}

enum State {
    Drawn { surface: Surface, damage: PixelRect },
    Pending { ticket: Ticket },
    Alt(Alt),
}

struct Block {
    list: Arc<DisplayList>,
    who: Claimant,
    state: State,
    /// The memory the drawing or the job holds, while it holds it. `None`
    /// for an alternative.
    charge: Option<Charged>,
}

/// The vector blocks of one document.
pub struct Host {
    tiler: Tiler,
    ledger: Arc<Mutex<Ledger>>,
    settings: Settings,
    scratch: Scratch,
    blocks: HashMap<BlockId, Block>,
}

impl Host {
    /// A host that draws tiled lists on `tiler` and charges `ledger`.
    #[must_use]
    pub fn new(tiler: Tiler, ledger: Arc<Mutex<Ledger>>, settings: Settings) -> Host {
        Host {
            tiler,
            ledger,
            settings,
            scratch: Scratch::default(),
            blocks: HashMap::new(),
        }
    }

    /// Give block `id` the drawing `list`, on behalf of `who`, replacing what
    /// it had. Its old job is cancelled and its old charge given back before
    /// the new list is charged.
    pub fn set(&mut self, id: BlockId, list: DisplayList, who: Claimant) {
        // Drop the old state first, so its charge is not counted against the
        // new one.
        self.blocks.remove(&id);
        let list = Arc::new(list);
        let (state, charge) = self.start(&list, who);
        self.blocks.insert(
            id,
            Block {
                list,
                who,
                state,
                charge,
            },
        );
    }

    /// Redraw block `id` at `size`: the same ops in a block of the new size,
    /// admitted and charged afresh (a larger block can be refused). Nothing
    /// happens for an unknown block or an unchanged size.
    pub fn resize(&mut self, id: BlockId, size: Size) {
        let Some(old) = self.blocks.get(&id) else {
            return;
        };
        if old.list.size() == size {
            return;
        }
        let list = DisplayList::new(size, old.list.ops().to_vec());
        let who = old.who;
        self.set(id, list, who);
    }

    /// Forget block `id`: its job is cancelled and its charge given back.
    pub fn remove(&mut self, id: BlockId) {
        self.blocks.remove(&id);
    }

    /// What to show for block `id`, or `None` for an unknown block.
    #[must_use]
    pub fn view(&self, id: BlockId) -> Option<View<'_>> {
        self.blocks.get(&id).map(|b| match &b.state {
            State::Drawn { surface, damage } => View::Drawn {
                surface,
                damage: *damage,
            },
            State::Pending { .. } => View::Pending,
            State::Alt(alt) => View::Alt(*alt),
        })
    }

    /// Take every drawing the worker has finished, and return the blocks whose
    /// view changed. Never blocks: call it every frame. A finished drawing for
    /// a list its block no longer holds is dropped.
    pub fn poll(&mut self) -> Vec<BlockId> {
        let mut changed = Vec::new();
        while let Some(outcome) = self.tiler.poll() {
            if let Some(id) = self.accept(outcome) {
                changed.push(id);
            }
        }
        changed
    }

    /// Admit, charge, plan and start one list.
    fn start(&mut self, list: &Arc<DisplayList>, who: Claimant) -> (State, Option<Charged>) {
        let mut raster = (self.settings.raster)();
        let admitted = match admit(list, raster.as_ref(), &self.settings.limits) {
            Ok(a) => a,
            Err(e) => return (State::Alt(Alt::Refused(e)), None),
        };
        let charge = match admitted.charge(&self.ledger, self.settings.resource, who) {
            Ok(c) => c,
            Err(e) => return (State::Alt(Alt::Charge(e)), None),
        };
        let state = match (self.settings.plan)(&admitted, list.size()) {
            Err(e) => State::Alt(Alt::Banding(e)),
            Ok(Place::Inline) => {
                let mut surface = Surface::new(list.size());
                let tol = self.settings.limits.tolerance;
                match draw(list, tol, raster.as_mut(), &mut surface, &mut self.scratch) {
                    Ok(damage) => State::Drawn { surface, damage },
                    Err(e) => State::Alt(Alt::Raster(e)),
                }
            }
            Ok(Place::Tiled { band_rows }) => {
                let job = Job::new(
                    Arc::clone(list),
                    self.settings.limits.tolerance,
                    raster,
                    band_rows,
                );
                State::Pending {
                    ticket: self.tiler.submit(job),
                }
            }
        };
        // An alternative holds no memory.
        let charge = (!matches!(state, State::Alt(_))).then_some(charge);
        (state, charge)
    }

    /// Put a finished drawing in the block waiting for it, if one still is.
    fn accept(&mut self, outcome: Outcome) -> Option<BlockId> {
        let (id, block) = self.blocks.iter_mut().find(
            |(_, b)| matches!(&b.state, State::Pending { ticket } if ticket.id() == outcome.id()),
        )?;
        block.state = match outcome {
            Outcome::Done {
                surface, damage, ..
            } => State::Drawn { surface, damage },
            Outcome::Abandoned { reason, .. } => {
                block.charge = None;
                State::Alt(Alt::Abandoned(reason))
            }
        };
        Some(*id)
    }
}
