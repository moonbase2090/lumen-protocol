//! The wire format of a vector drawing frame (Track 0 type 0x86): the types
//! of a frame, a strict decoder and an encoder, for one frame's payload.
//!
//! This crate has no dependencies and no unsafe code, so a program that draws
//! (an app) and the terminal that shows the drawing build the same bytes from
//! the same code. The terminal turns a decoded [`Put`] into a
//! `lumen-vector` display list; nothing here draws.
//!
//! A frame names a drawing by an `id` and either puts it (the whole drawing,
//! replacing any earlier one with that id) or deletes it. A put carries where
//! the drawing sits, its size in pixels, its alternative text and its ops as
//! plain numbers.
//!
//! All integers are big-endian. Coordinates are raw 24.8 fixed point (1/256
//! pixel) in `i32`, within [`COORD_LIMIT`].
//!
//! ```text
//! payload = op:u8  id:u32  body
//! op 1 put   body = place:u8 col:u16 row:u16 cols:u16 rows:u16
//!                   width_px:u16 height_px:u16 alt:string count:u16 ops
//! op 2 delete body = (empty)
//! op 3 query  body = (empty), id 0: asks the terminal for its capabilities
//! op 4 reply  body = version:u8 (1) max_payload:u32 max_ops:u16
//!                    max_elements:u16 max_cells_side:u16 max_drawings:u16
//!                    puts_per_drawing_per_sec:u16 puts_per_document_per_sec:u16
//!                    max_alt:u16 max_stops:u8 max_side_px:u16
//!                    (sent by the terminal, never by a producer)
//! place   0 flow: in the scrolling output, col and row are 0
//!         1 grid: anchored at a cell of the full-screen grid
//! string  len:u16 (<= MAX_ALT) then UTF-8 without control characters
//! op      tag:u8  1 fill non-zero | 2 fill even-odd | 3 stroke
//!         stroke only: width:i32 join:u8 (0 miter 1 round 2 bevel)
//!                      cap:u8 (0 butt 1 round 2 square) miter_limit:i32
//!         paint  path
//! paint   0 solid: r g b a (u8 each, straight alpha)
//!         1 linear: x0:i32 y0:i32 x1:i32 y1:i32 n:u8 (1..=4) then n of
//!                   offset:u16 r g b a
//! path    n:u16 then n elements, each tag:u8 then points (x:i32 y:i32):
//!         0 move 1 point | 1 line 1 | 2 quad 2 | 3 cubic 3 | 4 close 0
//! ```
//!
//! Every value is checked and none is clamped: a coordinate outside the
//! range, a count over its cap, an unknown tag, a stroke width below 1/256
//! pixel or a miter limit below 1, a gradient whose offsets decrease, bytes
//! left over or a frame that ends early refuses the whole frame. Counts are
//! checked against the bytes that remain before anything is allocated. These
//! caps bound the frame; the terminal's admission still costs the drawing
//! before it is drawn.

#![forbid(unsafe_code)]

/// Most ops in one frame.
pub const MAX_OPS: usize = 4_096;
/// Most path elements in one frame, all ops together.
pub const MAX_ELEMENTS: usize = 16_384;
/// Longest alternative text, in bytes.
pub const MAX_ALT: usize = 256;
/// Most columns or rows of a drawing's cell rectangle.
pub const MAX_CELLS_SIDE: u16 = 1_000;
/// Most stops of a gradient.
pub const MAX_STOPS: usize = 4;
/// Most bytes of a frame's payload (the Track 0 crate bounds the same number).
pub const MAX_PAYLOAD: usize = 65_536;
/// Largest side of a drawing in pixels.
pub const MAX_SIDE_PX: u16 = 16_384;
/// Coordinates are within plus or minus this, in 1/256 pixel (2^20 pixels).
pub const COORD_LIMIT: i32 = 1 << 28;
/// One pixel in raw coordinate units.
pub const ONE_PX: i32 = 256;

const OP_PUT: u8 = 1;
const OP_DELETE: u8 = 2;
const OP_QUERY: u8 = 3;
const OP_REPLY: u8 = 4;

/// A point, in raw 24.8 units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pt {
    /// Horizontal.
    pub x: i32,
    /// Vertical.
    pub y: i32,
}

/// Where a drawing sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// In the scrolling output, as its own block.
    Flow,
    /// Anchored at a cell of the full-screen grid.
    Grid,
}

/// A rectangle of cells: `col` and `row` count from 0 at the grid's top left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellRect {
    /// First column.
    pub col: u16,
    /// First row.
    pub row: u16,
    /// Width in columns, 1 to [`MAX_CELLS_SIDE`].
    pub cols: u16,
    /// Height in rows, 1 to [`MAX_CELLS_SIDE`].
    pub rows: u16,
}

/// Which points a fill covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// Winding number not zero.
    NonZero,
    /// Winding number odd.
    EvenOdd,
}

/// How two stroked segments meet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    /// Pointed, with a bevel past the miter limit.
    Miter,
    /// A circular arc.
    Round,
    /// A straight cut.
    Bevel,
}

/// How an open subpath's ends are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    /// Flat at the end point.
    Butt,
    /// A half circle.
    Round,
    /// A half square past the end point.
    Square,
}

/// A stroke's shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stroke {
    /// Width in raw units, at least 1.
    pub width: i32,
    /// Join.
    pub join: Join,
    /// Cap.
    pub cap: Cap,
    /// Miter limit as a ratio in raw units, at least [`ONE_PX`] (1.0).
    pub miter_limit: i32,
}

/// One gradient stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stop {
    /// 0 to 65535 along the gradient line.
    pub offset: u16,
    /// Straight-alpha colour: red, green, blue, alpha.
    pub rgba: [u8; 4],
}

/// What a fill or stroke is painted with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Paint {
    /// One straight-alpha colour: red, green, blue, alpha.
    Solid([u8; 4]),
    /// A linear gradient of 1 to [`MAX_STOPS`] stops in ascending offset order.
    Linear {
        /// Start of the gradient line.
        p0: Pt,
        /// End of the gradient line.
        p1: Pt,
        /// The stops.
        stops: Vec<Stop>,
    },
}

/// One path element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum El {
    /// Start a subpath.
    Move(Pt),
    /// A line to the point.
    Line(Pt),
    /// A quadratic curve: control, end.
    Quad(Pt, Pt),
    /// A cubic curve: two controls, end.
    Cubic(Pt, Pt, Pt),
    /// Close the subpath.
    Close,
}

/// One drawing op.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Draw {
    /// Fill a path.
    Fill {
        /// The path.
        path: Vec<El>,
        /// The rule.
        rule: Rule,
        /// The paint.
        paint: Paint,
    },
    /// Stroke a path.
    Stroke {
        /// The path.
        path: Vec<El>,
        /// The stroke.
        stroke: Stroke,
        /// The paint.
        paint: Paint,
    },
}

/// A drawing to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Put {
    /// Where it sits.
    pub place: Place,
    /// The cells it covers.
    pub cells: CellRect,
    /// The pixel size the drawing was made for: width, height.
    pub size_px: (u16, u16),
    /// The alternative text, shown when the drawing is refused or off.
    pub alt: String,
    /// The ops, drawn in order.
    pub ops: Vec<Draw>,
}

/// What a frame asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Show this drawing, replacing the one with the frame's id.
    Put(Put),
    /// Remove the drawing with the frame's id.
    Delete,
    /// Ask the terminal what it accepts. It answers with a reply frame
    /// ([`encode_capabilities`]); a terminal that does not draw vector frames
    /// does not answer.
    Query,
}

/// One frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// The producer's name for the drawing, scoped to the producer.
    pub id: u32,
    /// What to do with it.
    pub action: Action,
}

/// Why a frame was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireError {
    /// The payload ended early.
    Short,
    /// Bytes were left after the frame.
    Trailing,
    /// An operation, op, paint, join, cap, place or element tag is unknown.
    Tag,
    /// A count is over its cap, or more than the bytes left could hold.
    Count,
    /// A coordinate is outside the pixel range.
    Range,
    /// A cell rectangle or pixel size is empty or too large.
    Size,
    /// The alternative text is too long, not UTF-8 or holds a control character.
    Alt,
    /// A gradient or stroke value that is not allowed.
    Value,
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            WireError::Short => "the vector frame ends early",
            WireError::Trailing => "the vector frame has bytes left over",
            WireError::Tag => "the vector frame has an unknown tag",
            WireError::Count => "the vector frame has a count over its cap",
            WireError::Range => "a coordinate is outside the pixel range",
            WireError::Size => "a size is empty or too large",
            WireError::Alt => "the alternative text is not allowed",
            WireError::Value => "a gradient or stroke value is not allowed",
        })
    }
}

impl std::error::Error for WireError {}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], WireError> {
        if self.0.len() < n {
            return Err(WireError::Short);
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> Result<u8, WireError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, WireError> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, WireError> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn i32(&mut self) -> Result<i32, WireError> {
        let b = self.take(4)?;
        Ok(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn coord(&mut self) -> Result<i32, WireError> {
        let v = self.i32()?;
        if (-COORD_LIMIT..=COORD_LIMIT).contains(&v) {
            Ok(v)
        } else {
            Err(WireError::Range)
        }
    }
    fn point(&mut self) -> Result<Pt, WireError> {
        Ok(Pt {
            x: self.coord()?,
            y: self.coord()?,
        })
    }
    fn rgba(&mut self) -> Result<[u8; 4], WireError> {
        let b = self.take(4)?;
        Ok([b[0], b[1], b[2], b[3]])
    }
    fn alt(&mut self) -> Result<String, WireError> {
        let len = usize::from(self.u16()?);
        if len > MAX_ALT {
            return Err(WireError::Alt);
        }
        let text = std::str::from_utf8(self.take(len)?).map_err(|_| WireError::Alt)?;
        if text
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
        {
            return Err(WireError::Alt);
        }
        Ok(text.to_owned())
    }
}

/// Fewest bytes an op takes: tag, a solid paint and an empty path.
const MIN_OP_BYTES: usize = 1 + 5 + 2;
/// Fewest bytes a path element takes (a close).
const MIN_ELEMENT_BYTES: usize = 1;

/// Decode one frame's payload.
///
/// # Errors
///
/// A [`WireError`] for any malformed, oversize or out-of-range payload. The
/// terminal shows the frame as escaped text and does nothing else with it.
pub fn decode(payload: &[u8]) -> Result<Frame, WireError> {
    if payload.len() > MAX_PAYLOAD {
        return Err(WireError::Count);
    }
    let mut r = Reader(payload);
    let op = r.u8()?;
    let id = r.u32()?;
    let action = match op {
        OP_PUT => Action::Put(decode_put(&mut r)?),
        OP_DELETE => Action::Delete,
        OP_QUERY => Action::Query,
        _ => return Err(WireError::Tag),
    };
    if !r.0.is_empty() {
        return Err(WireError::Trailing);
    }
    Ok(Frame { id, action })
}

fn decode_put(r: &mut Reader<'_>) -> Result<Put, WireError> {
    let place = match r.u8()? {
        0 => Place::Flow,
        1 => Place::Grid,
        _ => return Err(WireError::Tag),
    };
    let cells = CellRect {
        col: r.u16()?,
        row: r.u16()?,
        cols: r.u16()?,
        rows: r.u16()?,
    };
    if !(1..=MAX_CELLS_SIDE).contains(&cells.cols)
        || !(1..=MAX_CELLS_SIDE).contains(&cells.rows)
        || (place == Place::Flow && (cells.col != 0 || cells.row != 0))
        || u32::from(cells.col) + u32::from(cells.cols) > u32::from(u16::MAX)
        || u32::from(cells.row) + u32::from(cells.rows) > u32::from(u16::MAX)
    {
        return Err(WireError::Size);
    }
    let size_px = (r.u16()?, r.u16()?);
    if !(1..=MAX_SIDE_PX).contains(&size_px.0) || !(1..=MAX_SIDE_PX).contains(&size_px.1) {
        return Err(WireError::Size);
    }
    let alt = r.alt()?;
    let count = usize::from(r.u16()?);
    if count > MAX_OPS || count * MIN_OP_BYTES > r.0.len() {
        return Err(WireError::Count);
    }
    let mut ops = Vec::with_capacity(count);
    let mut elements = 0usize;
    for _ in 0..count {
        ops.push(decode_op(r, &mut elements)?);
    }
    Ok(Put {
        place,
        cells,
        size_px,
        alt,
        ops,
    })
}

fn decode_op(r: &mut Reader<'_>, elements: &mut usize) -> Result<Draw, WireError> {
    let tag = r.u8()?;
    let stroke = if tag == 3 {
        let width = r.coord()?;
        let join = match r.u8()? {
            0 => Join::Miter,
            1 => Join::Round,
            2 => Join::Bevel,
            _ => return Err(WireError::Tag),
        };
        let cap = match r.u8()? {
            0 => Cap::Butt,
            1 => Cap::Round,
            2 => Cap::Square,
            _ => return Err(WireError::Tag),
        };
        let miter_limit = r.coord()?;
        if width < 1 || miter_limit < ONE_PX {
            return Err(WireError::Value);
        }
        Some(Stroke {
            width,
            join,
            cap,
            miter_limit,
        })
    } else {
        None
    };
    let rule = match tag {
        1 | 3 => Rule::NonZero,
        2 => Rule::EvenOdd,
        _ => return Err(WireError::Tag),
    };
    let paint = decode_paint(r)?;
    let path = decode_path(r, elements)?;
    Ok(match stroke {
        Some(stroke) => Draw::Stroke {
            path,
            stroke,
            paint,
        },
        None => Draw::Fill { path, rule, paint },
    })
}

fn decode_paint(r: &mut Reader<'_>) -> Result<Paint, WireError> {
    match r.u8()? {
        0 => Ok(Paint::Solid(r.rgba()?)),
        1 => {
            let (p0, p1) = (r.point()?, r.point()?);
            let n = usize::from(r.u8()?);
            if n == 0 || n > MAX_STOPS {
                return Err(WireError::Value);
            }
            let mut stops = Vec::with_capacity(n);
            for _ in 0..n {
                stops.push(Stop {
                    offset: r.u16()?,
                    rgba: r.rgba()?,
                });
            }
            if stops.windows(2).any(|w| w[1].offset < w[0].offset) {
                return Err(WireError::Value);
            }
            Ok(Paint::Linear { p0, p1, stops })
        }
        _ => Err(WireError::Tag),
    }
}

fn decode_path(r: &mut Reader<'_>, elements: &mut usize) -> Result<Vec<El>, WireError> {
    let n = usize::from(r.u16()?);
    *elements += n;
    if *elements > MAX_ELEMENTS || n * MIN_ELEMENT_BYTES > r.0.len() {
        return Err(WireError::Count);
    }
    let mut path = Vec::with_capacity(n);
    for _ in 0..n {
        path.push(match r.u8()? {
            0 => El::Move(r.point()?),
            1 => El::Line(r.point()?),
            2 => El::Quad(r.point()?, r.point()?),
            3 => El::Cubic(r.point()?, r.point()?, r.point()?),
            4 => El::Close,
            _ => return Err(WireError::Tag),
        });
    }
    Ok(path)
}

fn put_point(out: &mut Vec<u8>, p: Pt) {
    out.extend_from_slice(&p.x.to_be_bytes());
    out.extend_from_slice(&p.y.to_be_bytes());
}

/// Encode a frame's payload. The result decodes to an equal frame.
///
/// # Errors
///
/// The [`WireError`] the decoder would give the bytes: a count over its cap,
/// an alternative text that is too long, a value out of range.
pub fn encode(frame: &Frame) -> Result<Vec<u8>, WireError> {
    let mut out = Vec::new();
    match &frame.action {
        Action::Delete => {
            out.push(OP_DELETE);
            out.extend_from_slice(&frame.id.to_be_bytes());
        }
        Action::Query => {
            out.push(OP_QUERY);
            out.extend_from_slice(&frame.id.to_be_bytes());
        }
        Action::Put(p) => {
            out.push(OP_PUT);
            out.extend_from_slice(&frame.id.to_be_bytes());
            out.push(match p.place {
                Place::Flow => 0,
                Place::Grid => 1,
            });
            for v in [
                p.cells.col,
                p.cells.row,
                p.cells.cols,
                p.cells.rows,
                p.size_px.0,
                p.size_px.1,
            ] {
                out.extend_from_slice(&v.to_be_bytes());
            }
            let alt_len = u16::try_from(p.alt.len()).map_err(|_| WireError::Alt)?;
            out.extend_from_slice(&alt_len.to_be_bytes());
            out.extend_from_slice(p.alt.as_bytes());
            let count = u16::try_from(p.ops.len()).map_err(|_| WireError::Count)?;
            out.extend_from_slice(&count.to_be_bytes());
            for op in &p.ops {
                encode_op(&mut out, op)?;
            }
        }
    }
    // Hold the encoder to what the decoder accepts.
    decode(&out)?;
    Ok(out)
}

fn encode_op(out: &mut Vec<u8>, op: &Draw) -> Result<(), WireError> {
    let (paint, path) = match op {
        Draw::Fill { rule, paint, path } => {
            out.push(match rule {
                Rule::NonZero => 1,
                Rule::EvenOdd => 2,
            });
            (paint, path)
        }
        Draw::Stroke {
            stroke,
            paint,
            path,
        } => {
            out.push(3);
            out.extend_from_slice(&stroke.width.to_be_bytes());
            out.push(match stroke.join {
                Join::Miter => 0,
                Join::Round => 1,
                Join::Bevel => 2,
            });
            out.push(match stroke.cap {
                Cap::Butt => 0,
                Cap::Round => 1,
                Cap::Square => 2,
            });
            out.extend_from_slice(&stroke.miter_limit.to_be_bytes());
            (paint, path)
        }
    };
    match paint {
        Paint::Solid(c) => {
            out.push(0);
            out.extend_from_slice(c);
        }
        Paint::Linear { p0, p1, stops } => {
            out.push(1);
            put_point(out, *p0);
            put_point(out, *p1);
            out.push(u8::try_from(stops.len()).map_err(|_| WireError::Value)?);
            for s in stops {
                out.extend_from_slice(&s.offset.to_be_bytes());
                out.extend_from_slice(&s.rgba);
            }
        }
    }
    let n = u16::try_from(path.len()).map_err(|_| WireError::Count)?;
    out.extend_from_slice(&n.to_be_bytes());
    for el in path {
        match *el {
            El::Move(p) => {
                out.push(0);
                put_point(out, p);
            }
            El::Line(p) => {
                out.push(1);
                put_point(out, p);
            }
            El::Quad(c, p) => {
                out.push(2);
                put_point(out, c);
                put_point(out, p);
            }
            El::Cubic(c1, c2, p) => {
                out.push(3);
                put_point(out, c1);
                put_point(out, c2);
                put_point(out, p);
            }
            El::Close => out.push(4),
        }
    }
    Ok(())
}

/// What a terminal accepts, as it answers a query. A producer shapes its
/// drawings to these numbers instead of finding out by refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    /// The version of the reply layout, 1.
    pub version: u8,
    /// Most bytes of one frame's payload.
    pub max_payload: u32,
    /// Most ops in a drawing.
    pub max_ops: u16,
    /// Most path elements in a drawing.
    pub max_elements: u16,
    /// Most columns or rows of a drawing.
    pub max_cells_side: u16,
    /// Most live drawings.
    pub max_drawings: u16,
    /// Most puts of one drawing in a second; more are dropped.
    pub puts_per_drawing_per_sec: u16,
    /// Most puts of all drawings in a second; more are dropped.
    pub puts_per_document_per_sec: u16,
    /// Longest alternative text.
    pub max_alt: u16,
    /// Most gradient stops.
    pub max_stops: u8,
    /// Largest side of a drawing in pixels.
    pub max_side_px: u16,
}

impl Capabilities {
    /// The limits of this format, with the rate and count limits the terminal
    /// gives (a terminal may lower the numbers, never raise the format caps).
    #[must_use]
    pub fn format(
        max_drawings: u16,
        puts_per_drawing_per_sec: u16,
        puts_per_document_per_sec: u16,
    ) -> Capabilities {
        Capabilities {
            version: 1,
            max_payload: 65_536,
            max_ops: 4_096,
            max_elements: 16_384,
            max_cells_side: MAX_CELLS_SIDE,
            max_drawings,
            puts_per_drawing_per_sec,
            puts_per_document_per_sec,
            max_alt: 256,
            max_stops: 4,
            max_side_px: MAX_SIDE_PX,
        }
    }
}

/// The payload of a reply frame for `caps`.
#[must_use]
pub fn encode_capabilities(caps: &Capabilities) -> Vec<u8> {
    let mut out = vec![OP_REPLY];
    out.extend_from_slice(&0u32.to_be_bytes());
    out.push(caps.version);
    out.extend_from_slice(&caps.max_payload.to_be_bytes());
    for v in [
        caps.max_ops,
        caps.max_elements,
        caps.max_cells_side,
        caps.max_drawings,
        caps.puts_per_drawing_per_sec,
        caps.puts_per_document_per_sec,
        caps.max_alt,
    ] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    out.push(caps.max_stops);
    out.extend_from_slice(&caps.max_side_px.to_be_bytes());
    out
}

/// Read a reply frame's payload.
///
/// # Errors
///
/// [`WireError::Tag`] for another operation or version, [`WireError::Short`]
/// or [`WireError::Trailing`] for a wrong length.
pub fn decode_capabilities(payload: &[u8]) -> Result<Capabilities, WireError> {
    let mut r = Reader(payload);
    if r.u8()? != OP_REPLY || r.u32()? != 0 {
        return Err(WireError::Tag);
    }
    let version = r.u8()?;
    if version != 1 {
        return Err(WireError::Tag);
    }
    let caps = Capabilities {
        version,
        max_payload: r.u32()?,
        max_ops: r.u16()?,
        max_elements: r.u16()?,
        max_cells_side: r.u16()?,
        max_drawings: r.u16()?,
        puts_per_drawing_per_sec: r.u16()?,
        puts_per_document_per_sec: r.u16()?,
        max_alt: r.u16()?,
        max_stops: r.u8()?,
        max_side_px: r.u16()?,
    };
    if !r.0.is_empty() {
        return Err(WireError::Trailing);
    }
    Ok(caps)
}

/// Whether `payload` starts like a frame a terminal that draws would act on:
/// a put for the grid, or a delete or query, within [`MAX_PAYLOAD`]. It reads
/// at most six bytes and allocates nothing, so a caller can classify a frame
/// before spending anything on it; it does not say the frame decodes.
#[must_use]
pub fn is_drawable_header(payload: &[u8]) -> bool {
    if payload.len() < 5 || payload.len() > MAX_PAYLOAD {
        return false;
    }
    match payload[0] {
        OP_PUT => payload.len() > 5 && payload[5] == 1,
        OP_DELETE | OP_QUERY => payload.len() == 5,
        _ => false,
    }
}

/// The bytes that start every Track 0 frame: `ESC _`, the experiment-profile
/// tag, and so on up to the kind byte.
pub const ENVELOPE_HEADER: [u8; 10] = *b"\x1b_\x8aLUMEN\x01\xf3";
/// The Track 0 kind of a vector drawing frame.
pub const KIND_VECTOR: u8 = 0x86;
/// The length of an envelope's fixed part: header, kind and the `u32` length.
pub const ENVELOPE_FIXED: usize = ENVELOPE_HEADER.len() + 1 + 4;

/// `payload` wrapped in its Track 0 envelope:
/// `ENVELOPE_HEADER || 0x86 || u32_be(len) || payload`, ready to write to the
/// terminal.
///
/// # Errors
///
/// [`WireError::Short`] if `payload` is empty, [`WireError::Count`] if it is
/// longer than [`MAX_PAYLOAD`]. A frame carries 1 to [`MAX_PAYLOAD`] bytes.
pub fn encode_envelope(payload: &[u8]) -> Result<Vec<u8>, WireError> {
    if payload.is_empty() {
        return Err(WireError::Short);
    }
    if payload.len() > MAX_PAYLOAD {
        return Err(WireError::Count);
    }
    let len = u32::try_from(payload.len()).map_err(|_| WireError::Count)?;
    let mut out = Vec::with_capacity(ENVELOPE_FIXED + payload.len());
    out.extend_from_slice(&ENVELOPE_HEADER);
    out.push(KIND_VECTOR);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

/// `frame` encoded and wrapped in its envelope.
///
/// # Errors
///
/// The [`encode`] errors, or [`WireError::Count`] for an oversize payload.
pub fn encode_frame_envelope(frame: &Frame) -> Result<Vec<u8>, WireError> {
    encode_envelope(&encode(frame)?)
}

/// What [`scan_envelope`] found at the start of a byte stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scan<'a> {
    /// The bytes so far are the start of an envelope (or empty): read more.
    Need,
    /// The first `n` bytes are not a vector envelope (typed input, another
    /// frame kind, or an oversize length): drop them and scan again.
    Skip(usize),
    /// A whole envelope: `consumed` bytes, holding `payload`.
    Frame {
        /// Bytes to drop from the stream after using `payload`.
        consumed: usize,
        /// The frame's payload, for [`decode`] or [`decode_capabilities`].
        payload: &'a [u8],
    },
}

/// Find the next vector envelope at the start of `buf`, as a producer reading
/// the terminal's replies from its input does. The input also carries typed
/// bytes, so anything before an envelope is skipped. Never allocates, never
/// reads past `buf`, and never waits for more than a whole envelope:
/// [`ENVELOPE_FIXED`] plus [`MAX_PAYLOAD`] bytes, so a caller's buffer must
/// hold at least that many. An empty payload is not a frame.
#[must_use]
pub fn scan_envelope(buf: &[u8]) -> Scan<'_> {
    if let Some(at) = buf.iter().position(|b| *b == ENVELOPE_HEADER[0]) {
        if at > 0 {
            return Scan::Skip(at);
        }
    } else {
        return if buf.is_empty() {
            Scan::Need
        } else {
            Scan::Skip(buf.len())
        };
    }
    let shown = buf.len().min(ENVELOPE_HEADER.len());
    if buf[..shown] != ENVELOPE_HEADER[..shown] {
        return Scan::Skip(1);
    }
    if buf.len() < ENVELOPE_FIXED {
        return Scan::Need;
    }
    if buf[ENVELOPE_HEADER.len()] != KIND_VECTOR {
        return Scan::Skip(1);
    }
    let at = ENVELOPE_HEADER.len() + 1;
    let len = u32::from_be_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]]);
    let Ok(len) = usize::try_from(len) else {
        return Scan::Skip(1);
    };
    if len == 0 || len > MAX_PAYLOAD {
        return Scan::Skip(1);
    }
    let end = ENVELOPE_FIXED + len;
    match buf.get(ENVELOPE_FIXED..end) {
        Some(payload) => Scan::Frame {
            consumed: end,
            payload,
        },
        None => Scan::Need,
    }
}
