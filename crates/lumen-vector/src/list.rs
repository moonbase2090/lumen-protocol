//! The retained display list: paths, paints and the fill and stroke ops.
//!
//! A [`DisplayList`] is built once from already-decoded numbers, costed and
//! admitted whole, then kept and redrawn (on resize too). Nothing here parses a
//! string: colours, paths and styles arrive as numbers. Every value is bounded
//! by its type or checked by its constructor, and every coordinate is an
//! [`Fx`], so a list holds no float.
//!
//! The ops follow the Canvas 2D model: `move`, `line`, `quad`, `cubic`,
//! `close`, with `rect` and `arc` as fixed-size expansions into those; fill
//! with the non-zero or even-odd rule; stroke with a width, joins, a
//! miter limit and caps; solid colour with alpha or a linear gradient of at
//! most [`MAX_STOPS`] stops. The block rectangle always clips.

use crate::fixed::{Fx, NotFinite};
use crate::geom::{Point, Size};

/// A colour with straight (not premultiplied) alpha, as in CSS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgba8 {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
    /// Alpha, 255 opaque.
    pub a: u8,
}

impl Rgba8 {
    /// The colour `(r, g, b, a)`.
    #[must_use]
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Rgba8 {
        Rgba8 { r, g, b, a }
    }
}

/// The most stops a gradient may have.
pub const MAX_STOPS: usize = 4;

/// One gradient stop: an offset along the gradient (0 to 65535 for 0 to 1) and
/// its colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Stop {
    /// Position along the gradient line, 0 at `p0`, 65535 at `p1`.
    pub offset: u16,
    /// Colour at that position.
    pub color: Rgba8,
}

/// A linear gradient from `p0` to `p1` with one to [`MAX_STOPS`] stops in
/// non-decreasing offset order. Before the first stop and after the last the
/// end colours continue, as in Canvas 2D.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Gradient {
    p0: Point,
    p1: Point,
    stops: [Stop; MAX_STOPS],
    len: u8,
}

impl Gradient {
    /// A gradient along `p0` to `p1`.
    ///
    /// # Errors
    ///
    /// [`ListError::Stops`] when there are no stops, more than [`MAX_STOPS`],
    /// or their offsets decrease.
    pub fn new(p0: Point, p1: Point, stops: &[Stop]) -> Result<Gradient, ListError> {
        if stops.is_empty() || stops.len() > MAX_STOPS {
            return Err(ListError::Stops);
        }
        if stops.windows(2).any(|w| w[1].offset < w[0].offset) {
            return Err(ListError::Stops);
        }
        let mut all = [Stop::default(); MAX_STOPS];
        all[..stops.len()].copy_from_slice(stops);
        let len = u8::try_from(stops.len()).map_err(|_| ListError::Stops)?;
        Ok(Gradient {
            p0,
            p1,
            stops: all,
            len,
        })
    }

    /// Start of the gradient line.
    #[must_use]
    pub const fn p0(&self) -> Point {
        self.p0
    }

    /// End of the gradient line.
    #[must_use]
    pub const fn p1(&self) -> Point {
        self.p1
    }

    /// The stops, one to [`MAX_STOPS`].
    #[must_use]
    pub fn stops(&self) -> &[Stop] {
        &self.stops[..usize::from(self.len)]
    }
}

/// What a fill or stroke is painted with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Paint {
    /// One colour.
    Solid(Rgba8),
    /// A linear gradient.
    Linear(Gradient),
}

/// Which points are inside a path.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FillRule {
    /// Inside where the winding number is not zero.
    #[default]
    NonZero,
    /// Inside where the winding number is odd.
    EvenOdd,
}

/// How two stroked segments meet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Join {
    /// Extend the outer edges to a point, falling back to a bevel past the
    /// miter limit.
    #[default]
    Miter,
    /// A circular arc.
    Round,
    /// A straight cut.
    Bevel,
}

/// How an open subpath's ends are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Cap {
    /// Flat at the end point.
    #[default]
    Butt,
    /// A half circle.
    Round,
    /// A half square past the end point.
    Square,
}

/// A stroke's width, join, miter limit and cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StrokeStyle {
    width: Fx,
    join: Join,
    miter_limit: Fx,
    cap: Cap,
}

impl StrokeStyle {
    /// A stroke `width` pixels wide. Canvas 2D's defaults are a width of 1,
    /// [`Join::Miter`], a miter limit of 10 and [`Cap::Butt`].
    ///
    /// # Errors
    ///
    /// [`ListError::StrokeWidth`] unless `width > 0`; [`ListError::MiterLimit`]
    /// unless `miter_limit >= 1`.
    ///
    /// There is no upper bound beyond the coordinate range: the stroker's
    /// arithmetic is wide enough for any width and limit, the block clip keeps
    /// what a wide stroke draws inside the block, and admission charges its
    /// segments and work like any other op.
    pub fn new(width: Fx, join: Join, miter_limit: Fx, cap: Cap) -> Result<StrokeStyle, ListError> {
        if width <= Fx::ZERO {
            return Err(ListError::StrokeWidth);
        }
        if miter_limit < Fx::ONE {
            return Err(ListError::MiterLimit);
        }
        Ok(StrokeStyle {
            width,
            join,
            miter_limit,
            cap,
        })
    }

    /// Width.
    #[must_use]
    pub const fn width(&self) -> Fx {
        self.width
    }

    /// Join.
    #[must_use]
    pub const fn join(&self) -> Join {
        self.join
    }

    /// Miter limit, as a ratio in [`Fx`].
    #[must_use]
    pub const fn miter_limit(&self) -> Fx {
        self.miter_limit
    }

    /// Cap.
    #[must_use]
    pub const fn cap(&self) -> Cap {
        self.cap
    }
}

/// An angle in fixed point: 65536 units are one full turn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Angle(i32);

/// Units of [`Angle`] in one turn.
pub const TURN: i32 = 1 << 16;

impl Angle {
    /// The angle with this many 1/65536 turns. Values beyond ±64 turns
    /// saturate (an arc never sweeps more than one turn anyway).
    #[must_use]
    pub const fn from_units(units: i32) -> Angle {
        let limit = 64 * TURN;
        if units > limit {
            Angle(limit)
        } else if units < -limit {
            Angle(-limit)
        } else {
            Angle(units)
        }
    }

    /// The nearest angle to `radians`.
    ///
    /// # Errors
    ///
    /// [`NotFinite`] when `radians` is NaN or infinite.
    pub fn from_radians(radians: f64) -> Result<Angle, NotFinite> {
        if !radians.is_finite() {
            return Err(NotFinite);
        }
        let limit = f64::from(64 * TURN);
        let units = (radians / std::f64::consts::TAU * f64::from(TURN))
            .round()
            .clamp(-limit, limit);
        // Finite, integral and within ±2^22, so exact.
        #[allow(clippy::cast_possible_truncation)]
        let units = units as i32;
        Ok(Angle(units))
    }

    /// The angle in 1/65536 turns.
    #[must_use]
    pub const fn units(self) -> i32 {
        self.0
    }

    fn radians(self) -> f64 {
        f64::from(self.0) / f64::from(TURN) * std::f64::consts::TAU
    }
}

/// One element of a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PathEl {
    /// Start a new subpath at the point.
    MoveTo(Point),
    /// A straight line to the point.
    LineTo(Point),
    /// A quadratic Bézier with one control point, to the second point.
    QuadTo(Point, Point),
    /// A cubic Bézier with two control points, to the third point.
    CubicTo(Point, Point, Point),
    /// Close the subpath with a line back to its start.
    Close,
}

impl PathEl {
    /// How many points the element carries.
    #[must_use]
    pub const fn points(&self) -> u32 {
        match self {
            PathEl::MoveTo(_) | PathEl::LineTo(_) => 1,
            PathEl::QuadTo(..) => 2,
            PathEl::CubicTo(..) => 3,
            PathEl::Close => 0,
        }
    }
}

/// Elements one [`Path::rect`] adds.
pub const RECT_ELEMENTS: u32 = 5;

/// Most elements one [`Path::arc`] adds: a move or line to its start, then up
/// to four quarter-turn cubics.
pub const ARC_ELEMENTS: u32 = 5;

/// A path: subpaths of lines and curves.
///
/// Building follows Canvas 2D: a `line_to`, `quad_to` or `cubic_to` with no
/// current point starts a subpath at its first point instead.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Path {
    els: Vec<PathEl>,
    start: Option<Point>,
    current: Option<Point>,
}

impl Path {
    /// An empty path.
    #[must_use]
    pub fn new() -> Path {
        Path::default()
    }

    /// The elements, in order.
    #[must_use]
    pub fn elements(&self) -> &[PathEl] {
        &self.els
    }

    /// Start a subpath at `p`.
    pub fn move_to(&mut self, p: Point) {
        self.els.push(PathEl::MoveTo(p));
        self.start = Some(p);
        self.current = Some(p);
    }

    fn ensure(&mut self, p: Point) {
        if self.current.is_none() {
            self.move_to(p);
        }
    }

    /// A line to `p`.
    pub fn line_to(&mut self, p: Point) {
        self.ensure(p);
        self.els.push(PathEl::LineTo(p));
        self.current = Some(p);
    }

    /// A quadratic curve through control `c` to `p`.
    pub fn quad_to(&mut self, c: Point, p: Point) {
        self.ensure(c);
        self.els.push(PathEl::QuadTo(c, p));
        self.current = Some(p);
    }

    /// A cubic curve through controls `c1` and `c2` to `p`.
    pub fn cubic_to(&mut self, c1: Point, c2: Point, p: Point) {
        self.ensure(c1);
        self.els.push(PathEl::CubicTo(c1, c2, p));
        self.current = Some(p);
    }

    /// Close the current subpath. The current point goes back to its start.
    pub fn close(&mut self) {
        if self.current.is_some() {
            self.els.push(PathEl::Close);
            self.current = self.start;
        }
    }

    /// A closed rectangle at `(x, y)`, `w` by `h`, as Canvas 2D's `rect`:
    /// [`RECT_ELEMENTS`] elements.
    pub fn rect(&mut self, x: Fx, y: Fx, w: Fx, h: Fx) {
        let (x1, y1) = (x.saturating_add(w), y.saturating_add(h));
        self.move_to(Point::new(x, y));
        self.line_to(Point::new(x1, y));
        self.line_to(Point::new(x1, y1));
        self.line_to(Point::new(x, y1));
        self.close();
    }

    /// A circular arc as Canvas 2D's `arc`: centre `c`, `radius`, from angle
    /// `start` to `end` (clockwise on screen unless `anticlockwise`), joined
    /// to the current point by a line. A sweep of a full turn or more draws
    /// the whole circle. Adds at most [`ARC_ELEMENTS`] elements.
    ///
    /// A negative radius is taken as zero.
    pub fn arc(&mut self, c: Point, radius: Fx, start: Angle, end: Angle, anticlockwise: bool) {
        let r = radius.max(Fx::ZERO).to_f64();
        let (cx, cy) = (c.x.to_f64(), c.y.to_f64());
        let a0 = start.radians();
        let sweep = arc_sweep(start, end, anticlockwise);
        let at = |a: f64| point_f64(cx + r * a.cos(), cy + r * a.sin());
        let first = at(a0);
        if self.current.is_some() {
            self.line_to(first);
        } else {
            self.move_to(first);
        }
        if sweep == 0.0 {
            return;
        }
        // At most four pieces of at most a quarter turn each.
        let quarter = std::f64::consts::FRAC_PI_2;
        let pieces = if sweep.abs() <= quarter {
            1
        } else if sweep.abs() <= 2.0 * quarter {
            2
        } else if sweep.abs() <= 3.0 * quarter {
            3
        } else {
            4
        };
        let step = sweep / f64::from(pieces);
        let k = 4.0 / 3.0 * (step / 4.0).tan() * r;
        for i in 0..pieces {
            let s = a0 + step * f64::from(i);
            let e = s + step;
            let c1 = point_f64(
                cx + r * s.cos() - k * s.sin(),
                cy + r * s.sin() + k * s.cos(),
            );
            let c2 = point_f64(
                cx + r * e.cos() + k * e.sin(),
                cy + r * e.sin() - k * e.cos(),
            );
            self.cubic_to(c1, c2, at(e));
        }
    }
}

/// The signed sweep in radians, clamped to one turn, as Canvas 2D computes it.
fn arc_sweep(start: Angle, end: Angle, anticlockwise: bool) -> f64 {
    let diff = i64::from(end.units()) - i64::from(start.units());
    let turn = i64::from(TURN);
    let units = if !anticlockwise {
        if diff >= turn {
            turn
        } else {
            diff.rem_euclid(turn)
        }
    } else if -diff >= turn {
        -turn
    } else {
        -((-diff).rem_euclid(turn))
    };
    // |units| <= 65536, exact in f64.
    #[allow(clippy::cast_precision_loss)]
    let units = units as f64;
    units / f64::from(TURN) * std::f64::consts::TAU
}

/// A point from finite floats. The arc maths only produces finite values from
/// finite inputs; a non-finite value would become the origin, never a panic.
fn point_f64(x: f64, y: f64) -> Point {
    Point::new(
        Fx::from_f64(x).unwrap_or(Fx::ZERO),
        Fx::from_f64(y).unwrap_or(Fx::ZERO),
    )
}

/// One drawing operation.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Op {
    /// Fill the inside of `path`.
    Fill {
        /// The outline.
        path: Path,
        /// Which points are inside.
        rule: FillRule,
        /// What to paint them with.
        paint: Paint,
    },
    /// Stroke the outline of `path`.
    Stroke {
        /// The centre line.
        path: Path,
        /// Width, join, miter limit and cap.
        style: StrokeStyle,
        /// What to paint it with.
        paint: Paint,
    },
}

impl Op {
    /// The path the op draws.
    #[must_use]
    pub fn path(&self) -> &Path {
        match self {
            Op::Fill { path, .. } | Op::Stroke { path, .. } => path,
        }
    }

    /// The paint the op uses.
    #[must_use]
    pub fn paint(&self) -> &Paint {
        match self {
            Op::Fill { paint, .. } | Op::Stroke { paint, .. } => paint,
        }
    }
}

/// A block's drawing: its size, which also clips, and its ops in paint order.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DisplayList {
    size: Size,
    ops: Vec<Op>,
}

impl DisplayList {
    /// The list `ops` for a block of `size`. Admission decides whether it may
    /// be drawn.
    #[must_use]
    pub fn new(size: Size, ops: Vec<Op>) -> DisplayList {
        DisplayList { size, ops }
    }

    /// The block size (the clip).
    #[must_use]
    pub const fn size(&self) -> Size {
        self.size
    }

    /// The ops, in paint order.
    #[must_use]
    pub fn ops(&self) -> &[Op] {
        &self.ops
    }

    /// The same drawing for a resized block (the list is kept and redrawn).
    #[must_use]
    pub fn resized(&self, size: Size) -> DisplayList {
        DisplayList {
            size,
            ops: self.ops.clone(),
        }
    }
}

/// A value refused while building a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListError {
    /// A gradient had no stops, too many, or offsets out of order.
    Stops,
    /// A stroke width of zero or less.
    StrokeWidth,
    /// A miter limit below 1.
    MiterLimit,
}

impl std::fmt::Display for ListError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ListError::Stops => write!(f, "a gradient needs 1 to {MAX_STOPS} stops in order"),
            ListError::StrokeWidth => write!(f, "a stroke width must be above 0"),
            ListError::MiterLimit => write!(f, "a miter limit must be at least 1"),
        }
    }
}

impl std::error::Error for ListError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn close_to(p: Point, x: f64, y: f64) -> bool {
        (p.x.to_f64() - x).abs() <= 1.0 / 256.0 && (p.y.to_f64() - y).abs() <= 1.0 / 256.0
    }

    #[test]
    fn a_rect_is_five_elements_and_closes() {
        let mut p = Path::new();
        p.rect(
            Fx::from_px(1),
            Fx::from_px(2),
            Fx::from_px(3),
            Fx::from_px(4),
        );
        assert_eq!(p.elements().len(), RECT_ELEMENTS as usize);
        assert_eq!(p.elements()[2], PathEl::LineTo(Point::px(4, 6)));
        assert_eq!(p.elements()[4], PathEl::Close);
    }

    #[test]
    fn a_full_circle_is_a_move_and_four_cubics_ending_where_it_began() {
        let mut p = Path::new();
        p.arc(
            Point::px(10, 10),
            Fx::from_px(5),
            Angle::from_units(0),
            Angle::from_units(TURN),
            false,
        );
        let els = p.elements();
        assert_eq!(els.len(), ARC_ELEMENTS as usize);
        assert_eq!(els[0], PathEl::MoveTo(Point::px(15, 10)));
        let end = |el: PathEl| match el {
            PathEl::CubicTo(_, _, e) => Some(e),
            _ => None,
        };
        assert!(
            end(els[4]).is_some_and(|e| close_to(e, 15.0, 10.0)),
            "{:?}",
            els[4]
        );
        // A quarter turn clockwise on screen goes down, to (10, 15).
        assert!(
            end(els[1]).is_some_and(|e| close_to(e, 10.0, 15.0)),
            "{:?}",
            els[1]
        );
    }

    #[test]
    fn an_arc_never_adds_more_than_its_fixed_count() {
        for (s, e, ccw) in [
            (0, 100 * TURN, false),
            (0, -3 * TURN, true),
            (5, 5, false),
            (TURN, 0, false),
        ] {
            let mut p = Path::new();
            p.move_to(Point::px(0, 0));
            p.arc(
                Point::px(0, 0),
                Fx::from_px(3),
                Angle::from_units(s),
                Angle::from_units(e),
                ccw,
            );
            assert!(
                p.elements().len() <= 1 + ARC_ELEMENTS as usize,
                "{s} {e} {ccw}"
            );
        }
    }

    #[test]
    fn gradients_and_strokes_check_their_bounds() {
        let stop = |o| Stop {
            offset: o,
            color: Rgba8::default(),
        };
        let (a, b) = (Point::px(0, 0), Point::px(1, 0));
        assert!(Gradient::new(a, b, &[]).is_err());
        assert!(Gradient::new(a, b, &[stop(0); 5]).is_err());
        assert!(Gradient::new(a, b, &[stop(9), stop(3)]).is_err());
        assert_eq!(
            Gradient::new(a, b, &[stop(0), stop(0), stop(65535)]).map(|g| g.stops().len()),
            Ok(3)
        );
        let ten = Fx::from_px(10);
        assert!(StrokeStyle::new(Fx::ZERO, Join::Miter, ten, Cap::Butt).is_err());
        assert!(StrokeStyle::new(Fx::ONE.neg(), Join::Miter, ten, Cap::Butt).is_err());
        assert!(StrokeStyle::new(Fx::MAX, Join::Miter, Fx::MAX, Cap::Butt).is_ok());
        assert!(StrokeStyle::new(Fx::ONE, Join::Miter, Fx::from_raw(255), Cap::Butt).is_err());
        assert!(StrokeStyle::new(Fx::ONE, Join::Round, ten, Cap::Square).is_ok());
    }

    #[test]
    fn segments_without_a_current_point_start_a_subpath() {
        let mut p = Path::new();
        p.line_to(Point::px(3, 3));
        assert_eq!(
            p.elements(),
            &[
                PathEl::MoveTo(Point::px(3, 3)),
                PathEl::LineTo(Point::px(3, 3))
            ]
        );
    }
}
