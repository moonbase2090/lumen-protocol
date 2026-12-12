# Vector drawing frame (Track 0 type 0x86)

Status: proposal, decided by the maintainers' plan for the terminal's vector
drawing path. The byte layout is the phase 0.5 experiment profile and is not
normative, as for the other Track 0 frames.

## Decision

Full-screen programs need to show drawings (charts, bars, sparklines,
gradients) that are replaced in place, many times a second. Two designs
existed for a drawing frame; one is kept.

- **Type 0x85 stays the declarative chart** (merged). A producer sends data;
  the terminal lays it out and paints it with its own painter. It is not
  changed.
- **Type 0x86 carries a display list for `lumen-vector`.** The producer sends
  the drawing itself (paths, fills, strokes, solid and gradient paints) as
  numbers. There is one vector model in the terminal: `lumen-vector`, with its
  admission limits, its ledger charge and its inline or banded drawing.
- **The earlier draft that claimed 0x85 for its own op set is superseded** and
  is closed. It kept a second path model and a second rasteriser beside
  `lumen-vector`, so `lumen-vector`'s admission limits would not have applied
  to it. What carries over: hard caps on untrusted input, the test ideas, and
  moving the conformance "unknown kind" vectors off the type it took (they
  now use 0x87).

Text is not an op. Labels stay cell text next to the drawing, in the
terminal's own face and escaping.

## Payload

Defined and decoded by the `lumen-vector-wire` crate: no dependencies, Rust
1.88, so a producer builds the same bytes with the same code as the terminal.
`lumen-vector` re-exports it (`lumen_vector::wire`) and turns a decoded put
into a display list. The Track 0 crate only bounds and carries the bytes (1 to
65,536) as it does for a chart. See the crate documentation for the byte
layout, and `conformance/vectors/vector-frames.txt` for golden payloads that
producers should match byte for byte. In short: an operation (put or delete), the
drawing's `id`, and for a put its place, cell rectangle, pixel size, alt text
and ops.

- `id` names the drawing within its producer. A put with an id that is already
  live **replaces** it; a delete removes it. A drawing is never appended.
- Place `flow` is a block in the scrolling output. Place `grid` is a cell
  rectangle of the full-screen grid (added with the terminal's grid placement;
  until then the terminal shows the frame as escaped text).
- The decoder refuses the whole frame for any value outside its range, count
  over its cap, unknown tag, bad length or bytes left over. It never clamps.
  The caps are 4096 ops, 16,384 path elements, 4 gradient stops, 256 bytes of
  alt text and 1000 by 1000 cells.
- A refused frame is shown as escaped text, as any refused Track 0 frame is.

## Query and reply

A producer asks what the terminal accepts with a frame of operation 3 (query,
id 0). A terminal that draws vector frames answers with a frame of the same
type whose payload is operation 4 (reply): the layout version (1), the format
caps and the count and rate limits above. A terminal that does not draw them
does not answer, and the producer falls back to cells. There is no separate
capability bit.

## Where a drawing is drawn

A vector frame is drawn only on the alternate screen, for place grid, and not
under tmux or screen; anywhere else it is shown as escaped text, like any
frame the terminal cannot use. The drawings are forgotten when the alternate
screen ends and on a reset. A producer therefore sends its first frame (and
the query) after it has entered the alternate screen, in a later write than
the switch itself.

## Envelope and reading replies

A program does not build the Track 0 envelope itself. The wire crate wraps a
payload (`encode_envelope`, or `encode_frame_envelope` for a frame) as
`ESC _ 0x8a "LUMEN" 0x01 0xf3`, the kind `0x86`, a big-endian `u32` length and
the payload, and refuses an empty payload or one over 65,536 bytes. The terminal's own
emitter produces the same bytes (a test compares them).

The reply to a query comes back on the program's input, mixed with typed
bytes. `scan_envelope(buf)` finds the next envelope at the start of `buf`:
`Need` (read more), `Skip(n)` (those bytes are not a vector envelope: drop
them), or `Frame { consumed, payload }` (use `decode_capabilities(payload)`,
then drop `consumed`). It never allocates, never waits for more than a
whole envelope (the 15-byte fixed part plus 65,536 payload bytes, so size the
buffer for that), treats an empty payload as not a frame, and resynchronises one byte at a time after another frame kind
or an oversize length.

A frame is length-framed and has no string terminator of its own, so a
terminal that does not know it would keep reading the string. A program that
sends the query to a terminal it cannot identify should follow it with
`ESC \` (the string terminator): the query holds no ESC or 0x9c byte, a
terminal that knows the frame ignores the extra terminator, and one that does
not ends the string there. Send the query only after entering the alternate
screen, and treat no reply as "draw cells".

## Budgets (proposed)

A drawing is a producer's own output, so it counts against the producer's
existing allowances: 2,000 frames and 8 MiB a second. On top of them:

| limit | value | why |
|-------|-------|-----|
| payload per frame | 64 KiB | a chart of about 1000 points fits with room |
| puts per drawing per second | 120 | twice a 60 Hz frame rate, for a late or doubled frame |
| puts per document per second | 480 | four busy drawings at the above rate |
| live drawings per document | 64 | as grids |
| memory a draw may hold | admission's `max_bytes` (256 MiB), charged to the ledger before anything is allocated | existing |

A put over a rate is dropped whole and the drawing it would replace stays
shown. It is not turned into text, so a producer that briefly sends too fast
shows no flicker, only fewer updates. The terminal draws at most the newest
put of a drawing in each frame.

These numbers are proposals for review; the enforcement lands with the
terminal hook.

## Plan

1. This change: the frame type, the wire decoder and encoder with tests, and
   this document.
2. The terminal hook: the drawing table keyed by id, `lumen-vector`'s host,
   atomic replacement, damage, the budgets above.
3. Grid placement for full-screen programs, and the 60 frames a second proof.
