+++
title = "Vector drawing and charts"
weight = 125
+++

> Lumen Protocol v0, revision 28 (frozen snapshot). © Moonbase 2090 LLC. Licensed under CC-BY-4.0. Report security issues privately via GitHub private vulnerability reporting or security@lumenprotocol.org.

# Vector drawing and charts {#draw}

Two Track 0 block kinds draw pictures instead of text. A **chart block** carries series data and a style, and the terminal lays out and paints the chart itself. A **vector drawing block** carries a display list: paths, fills, strokes and paints, as numbers. Both are inert content inside the [unverified output container](@/spec/v0/trust.md#trust.must1-structure). Neither carries authority, reads anything back, or draws outside its own block, and both always carry alternative text.

Every limit, refusal and fallback in this section is part of the security model. A picture is never drawn in part, cut short or clamped to fit. What is shown instead depends on where it fails:

- **A decoded block that cannot be drawn shows its alternative text.** That covers a chart or a display list refused by its caps or its admission limits, by its memory charge, by its banding or at the ceiling ([Timing](#draw.timing)), a chart switched off by `charts = false`, and a chart from an unsigned producer on a possible SSH session.
- **A frame that cannot be decoded renders as escaped text**, as any refused Track 0 frame does: a chart payload the chart parser refuses, and a vector drawing frame its decoder refuses. A frame that is not decoded has no alternative text to show.
- **A vector drawing frame outside the place where vector frames are drawn renders as escaped text** ([Vector drawing frame](#draw.frame)).
- **A vector drawing put over a rate limit is dropped whole.** The drawing it would have replaced stays shown, and nothing else is shown for the dropped put.

## Status in this revision {#draw.status}

- **Normative:** the display list model, its coverage rule and its out-of-scope list ([Display list](#draw.list)); whole-list admission and refusal ([Admission](#draw.admission)); the shape of the timing rule ([Timing](#draw.timing)); the alternative-text fallbacks; and the chart rules other than its byte layout and its cap values ([Chart block](#draw.chart)).
- **Experiment profile, not normative:** the byte layouts of the chart frame (type 0x85) and the vector drawing frame (type 0x86), as for the other [Track 0 frames](@/spec/v0/transport.md#transport.types).
- **Proposed starting values:** the budget limits in [Limits](#draw.limits), the weights of the work estimate ([Admission](#draw.admission)), the timing values, the budgets of the vector drawing frame, and the chart caps. They may change with measurement, as [Conformance language](@/spec/v0/_index.md#conformance-language) allows.
- **Review:** this section has not yet had the independent adversarial review described in [Review](@/spec/v0/_index.md#review). Like the notifications section, it does not count toward any gate until a security-focused review by someone other than its author is recorded.
- **Reference implementation:** the reference terminal draws chart blocks. Its vector crate admits, charges and draws display lists, in place or off the render thread in bands, but in this revision no frame carries a display list to it: a frame of type 0x86 renders as escaped text, as for any unsealed type it does not define. It estimates work in nanoseconds of the reference core and places each list by that estimate ([Timing](#draw.timing)). Its vector crate has the per-producer work budget and the resolution of a local setting and policy, but the reference terminal applies neither yet: it uses the default limits.

## Vector drawing block {#draw.vector}

### Display list {#draw.list}

A vector drawing is a **retained, validated display list**: a block size and a sequence of ops in paint order. It is decoded from numbers only: nothing in it is a string to parse, except the alternative text, which is never drawn as part of the picture.

**Block and coordinates.** The block is `width × height` pixels, each side from 1 to 16,384. The block rectangle is the clip, and it is always on: nothing an op draws lands outside it. Block space has its origin at the top-left corner, x to the right and y down. Every coordinate and length is a signed 24.8 fixed-point number (1/256 pixel), with magnitude at most 2^20 pixels. There are no floating-point values in a list.

**Ops.**

- `fill(path, rule, paint)`: paints the inside of the path, by the non-zero or the even-odd rule.
- `stroke(path, style, paint)`: paints the outline of the path. The stroke is expanded into closed outlines that are filled by the non-zero rule.

**Path elements.** A path is a sequence of `move` (start a subpath at a point), `line` (to a point), `quad` (one control point, to a point), `cubic` (two control points, to a point) and `close` (a line back to the start of the subpath). As in Canvas 2D, a `line`, `quad` or `cubic` with no current point starts a subpath at its first point.

**Fixed-size expansions.** `rect` and `arc` are not elements. They are defined expansions into the elements above, with a size fixed in advance, so admission counts them as what they expand to:

- `rect(x, y, w, h)` is exactly 5 elements: a `move`, three `line`s and a `close`.
- `arc(centre, radius, start, end, anticlockwise)` is at most 5 elements: a `line` from the current point to the start of the arc (a `move` if there is no current point), then at most four `cubic`s of at most a quarter turn each. Angles are in 1/65536 of a turn. The sweep is computed as Canvas 2D computes it and never exceeds one turn. A negative radius is taken as zero.

**Stroke style.** A width greater than zero; a join, one of miter, round or bevel; a miter limit of at least 1, as a ratio to half the width, past which a miter join falls back to a bevel, as in Canvas 2D; and a cap, one of butt, round or square. A round join or cap is a disc of half the width, as a polygon of at most 4,096 sides. A square cap extends the end by half the width. A zero-length piece is skipped, and a subpath with no length draws nothing.

**Paint.** A solid colour, as 8-bit red, green, blue and straight (not premultiplied) alpha; or a linear gradient from `p0` to `p1` with 1 to 4 stops, each an offset from 0 to 65535 and a colour, in non-decreasing offset order. Before the first stop and after the last, the end colours continue. Gradient colours are interpolated premultiplied, at pixel centres. A gradient whose two points coincide paints nothing.

**Curves.** Curves are flattened into line segments at a tolerance: 1/4 pixel by default, never finer than 1/16 pixel. A curve is cut into pieces of equal parameter step, at most 1,024. The number of pieces is computed from the control points before anything is flattened, by the same rule that admission charges. With `tol` the tolerance in raw units and `L1(a, b, c)` the sum of the absolute raw x and y components of `a - 2b + c`:

- a quadratic from `p0` through `p1` to `p2` is cut into the smallest `n ≥ 1` with `n² ≥ ⌈L1(p0, p1, p2) / (4 tol)⌉`;
- a cubic from `p0` through `p1` and `p2` to `p3` is cut into the smallest `n ≥ 1` with `n² ≥ ⌈3 max(L1(p0, p1, p2), L1(p1, p2, p3)) / (4 tol)⌉`;
- either is capped at 1,024.

**Segment count of a fill.** The segments admission charges for a fill path are: 1 for each `move` (the closing edge of the subpath it starts), 1 for each `line`, the pieces above for each `quad` and `cubic`, and 2 for each `close` (its own edge, and the closing edge of a subpath that may follow at the same point). A `rect` therefore counts 6 segments.

**Segment count of a stroke.** A stroke is charged, before anything is flattened or expanded:

`segments = P × (4 + J) + S × 2C`

- `P` is the segment count of the same path as a fill, by the rule above: each piece of the centre line is widened into a rectangle of 4 segments and gets one join.
- `S` is the number of `move` and `close` elements in the path. Each can start a subpath, and each subpath gets two caps.
- `J`, the segments of one join: 4 for miter, 3 for bevel, and `D` for round.
- `C`, the segments of one cap: 0 for butt, 4 for square, and `D` for round.
- `D`, the sides of the disc for a round join or cap, with `r = ⌊width / 2⌋` and `tol` the tolerance (never below 16), both in raw units: the fewest `n` of 8, 16, 32, 64, 128, 256, 512, 1,024 and 2,048 for which `r × s(n) ≤ tol × 2^40`, and 4,096 when there is none. `s(n)` is `1 - cos(π / n)` in 40-bit fixed point, with these exact values:

| `n` | `s(n)` | Largest `r` for `n` at the default tolerance (64) |
|---|---|---|
| 8 | 83,695,339,119 | 840 |
| 16 | 21,126,807,622 | 3,330 |
| 32 | 5,294,449,012 | 13,291 |
| 64 | 1,324,409,907 | 53,132 |
| 128 | 331,152,348 | 212,496 |
| 256 | 82,791,201 | 849,954 |
| 512 | 20,697,996 | 3,399,785 |
| 1,024 | 5,174,509 | 13,599,115 |
| 2,048 | 1,293,630 | 54,396,345 |

The stroker draws round joins and caps with the same `D`, so the count is an upper bound on the segments it makes.

**Coverage.** For each pixel, the winding area `A` is the integral, over the pixel's square, of the winding number of each point, where a segment going down counts +1 and one going up counts -1. The non-zero rule gives coverage `min(|A|, 1)`. The even-odd rule folds `|A|` into a triangle wave: with `t = |A| mod 2`, coverage is `t` when `t ≤ 1` and `2 - t` otherwise. The 8-bit coverage is `round(255 × coverage)`, halves up. An implementation MUST be within one 8-bit step of this in every pixel.

**Composition.** Ops are drawn in order onto a premultiplied RGBA8 surface the size of the block, which starts transparent. Each covered pixel is shaded with the op's paint and blended source-over. How the block's surface is composed with the document or the grid is outside this section.

**Never in scope.** A display list has no text, no string parsing, no readback of pixels or of anything else, no blend over a region beyond source-over of its own ops, and no boolean path operations. These are excluded by design, not deferred. Labels for a drawing are text drawn by the terminal next to it, in the terminal's own face and under its escaping rules.

### Admission {#draw.admission}

A terminal MUST cost the whole list in one pass before anything is drawn, flattened or allocated for it, and MUST refuse the whole list if it is over any limit. The pass works out, from the control points alone:

- the number of ops and of path elements;
- the segments of each op after flattening, and for a stroke after expansion, as an upper bound computed by the same rule the flattener uses to cut each curve, so a drawing never makes more segments than were charged;
- the segments of the whole list;
- the **work**, an estimate in nanoseconds of the reference core: `⌈(946,632 × ops + 3,255 × segments + 211 × scan + 702 × shade) / 100⌉`, where `ops` is the number of ops in the list, and `segments`, `scan` and `shade` are summed over the ops costed so far. An op's **shade** is its columns times its rows times its paint weight. Its **scan** is the smaller of its segments times its rows and a tighter bound summed over its path elements: a move counts the op's rows; a line, `⌈|dy|⌉ + 1` rows for its vertical step `dy` in pixels; a curve, the ceiling of the vertical length of its control polygon in pixels, plus its pieces; a close, twice the op's rows. For a stroke that sum is doubled (the two sides of each piece), plus its segments times `2 × ⌈reach / 256⌉ + 2` (the ends, joins and caps, which span at most the reach each way). An op's columns and rows are the whole pixels spanned by the bounds of its control points, from the floor of the low edge to the ceiling of the high edge, clipped to the block; a stroke's bounds are first grown on every side by its **reach**, in raw units: with `half = ⌊(width + 1) / 2⌋`, the reach is `⌈half × k / 256⌉ + 1`, where `k` is the larger of the miter limit and 512 for a miter join (the miter limit in raw units, so 512 is a ratio of 2), 512 for a square cap with any other join (the square root of 2, rounded up to 2), and 256 otherwise; the one raw unit more covers a miter tip or a point of a round join rounded to the grid. The paint weight is 1 for a solid colour and 1 plus the number of stops for a gradient. The four weights, in hundredths of a nanosecond, are *proposed*: they were fitted on a clean arm64 Linux machine to the 95th percentile of the slower of the two reference rasterizers over the eight lists of the reference workload corpus, scaled so that no list is estimated at less than it took, and widened by a further tenth. They are meant to be refitted, and the work vectors restated with them;
- the **memory** the draw can hold at once: the surface, the segments of the largest op before and after the clip, and the rasterizer's own scratch.

Every sum and product is computed in checked arithmetic at least 128 bits wide. An overflow is a refusal, never a wrapped or saturated value. The op count is checked first. The ops are then costed one by one in paint order, each against the element, per-op segment, list segment and work limits as its cost is added, and the memory is checked last. The first limit found exceeded is the reason given. The producer's rolling budget, where it applies, is checked after a list has passed all the others.

| Refusal kind | Meaning |
|---|---|
| `too_many_ops` | more ops than `max_ops` |
| `too_many_elements` | more path elements, all ops together, than `max_elements` |
| `op_too_complex` | one op over `max_op_segments` |
| `too_many_segments` | the list over `max_segments` |
| `over_work` | the list over `max_work` |
| `over_memory` | the draw over `max_bytes` |
| `producer_busy` | *proposed*: the producer has used its rolling work budget ([Timing](#draw.timing)) |
| `overflow` | a cost does not fit in 128 bits; the list is far over every limit |

**Memory is charged before it is used.** The memory of an admitted list is charged to the document's budget, against the producer's share ([Budget shares](@/spec/v0/security.md#security.budget-shares); 25% for an unsigned producer), before the draw allocates anything. It is given back when the drawing is replaced or removed. A charge the budget refuses is a refusal like any other.

**Retained.** An admitted drawing is kept and drawn again when its block's size changes. A redraw at a new size is admitted and charged again at that size, and a refusal then shows the alternative text.

**Fallback.** A refused list draws nothing. The block shows its alternative text instead, as escaped text under the [Track 0 rules](@/spec/v0/trust.md). A refusal is never retried with the list cut short.

### Timing {#draw.timing}

The aim is that the render path never waits on a large drawing: a list is drawn on the render path only when its estimated work fits one frame, and anything larger is drawn off the render thread, in bands, under a total ceiling. The rules of this revision, which the reference implementation follows, are below; the proposed guarantees are listed separately after them. Every time bound here is on an **estimate** of work made before drawing. Nothing below interrupts a draw that turns out slower than its estimate, except where it says so.

**Rules in this revision.**

- **Placement per list.** When a list is admitted, its estimated work decides where it is drawn: on the render path (inline) when it is at most `inline_work` (16 ms), and otherwise off the render thread in bands. The decision is made for each list on its own. This revision defines no cumulative budget for a frame: several lists placed inline for the same frame are each drawn in full.
- **Inline draws are not interrupted.** An inline draw that takes longer than its estimate runs to completion on the render path.
- **Off the render thread, in bands.** The worker takes one list at a time, in the order they were submitted. It prepares the list (flattening, stroking and clipping) in one step that is not interrupted, then draws it in bands of rows. The band height is the tallest whose estimated work fits a time slice of 4 ms, a quarter of a frame, with a minimum of one row: when even one row is estimated over the slice, the list is drawn one row at a time, still off the render thread. The total ceiling below then applies to the banding chosen. Drawing in bands gives exactly the pixels of drawing the whole block at once. The block shows its alternative text until the drawing is done. A newer list, a resize or a removal cancels the older draw, and the worker notices it before the prepare, after it and before each band. A terminal that gets newer lists faster than a large one can be drawn MAY instead let the draw in progress finish, show it, and then draw only the newest list it was given meanwhile (a list that arrives while one is held replaces it); a resize or a removal still cancels. Bright does this, so a block replaced at 60 Hz shows pictures at the pace the worker can make them, never none.
- **Total ceiling.** `max_work` is 250 ms of the reference core, so the up-front refusal and the worker's measured ceiling use the same number. A list whose estimated total work, summed over the bands of the height chosen above, is over `max_work` is refused whole before anything is drawn (`over_work`). A list whose rows are each over the slice is not refused for that alone: it is drawn if its one-row banding fits `max_work`. The worker also measures the time since it started the list, and checks it after the prepare and before each later band: if more than the ceiling has passed, the draw is abandoned and the alternative text stays. Time spent waiting in the worker's queue does not count. The elapsed time is not checked after the last band, so a draw that passes the ceiling while it draws its last band is completed and shown. A draw can therefore end past the ceiling by the time of one band, and the band's size bounds that only by estimate.

**Proposed guarantees.** These are not in the reference implementation of this revision.

- **Inline within one frame.** The inline lists drawn in one frame together have an estimated work of at most `inline_work`: a list that would take the frame's total over it is drawn off the render thread instead. A list is never split between the two.
- **Per-producer rolling budget.** Each producer has a budget of estimated work admitted in any one-second sliding window (500 ms of the reference core). A list that would exceed it is refused whole (`producer_busy`), so resubmitting a drawing cannot occupy a core.

The fitted estimate errs high: every list in the reference corpus is estimated at no less than its measured time on the reference core. A slower machine, or an input the corpus does not resemble, can still take longer than its estimate. That case is an accepted residual risk ([Work estimate error](@/spec/v0/threat-model.md#threat.residuals)).

### Limits and the capability query {#draw.limits}

Every limit has a stable name, so a producer can shape a list that will be admitted instead of learning the limits by refusal. There are two kinds:

- **Format limits** are fixed by the format. They are part of what a list means, and no setting changes them.
- **Budget limits** have a default. A local terminal setting can raise one, and policy can lower one; policy always has the last word. The resolved value is `min(policy, max(default, local))`. The tolerance works the other way, since a finer one is more work: its resolved value is `max(policy, min(default, local))`, and never finer than the finest tolerance. The local setting uses the same names, under `[vector.limits]`. *Proposed:* the reference implementation of this revision uses the defaults only.

The answer to a capability query lists the format limits, then the budget limits, each by name with the value in force. No name is listed twice. In the experiment profile the only query a producer can send is the one in the [vector drawing frame](#draw.frame), and its reply (layout version 1) carries the frame's caps and rates, not this named list. Carrying the named limits in the reply is proposed.

**Format limits.**

| Name | Value | Reason |
|---|---|---|
| `fraction_bits` | 8 | Coordinates are 24.8 fixed point: 1/256 pixel is finer than any display can show, and integer arithmetic gives the same pixels everywhere. |
| `coordinate_range_px` | 1,048,576 (2^20) | The overflow bound the geometry rests on: the difference of two coordinates fits 32 bits and the product of two differences fits 64. It is 64 widths of the largest block, so geometry can reach well past an edge. |
| `max_side_px` | 16,384 | Twice the width of an 8K display, so a block can cover any current screen at 2x. It keeps a row of coverage sums within 32 bits, and bounds a whole-block surface at 1 GiB, which `max_bytes` bounds far lower. |
| `max_gradient_stops` | 4 | Enough for the fills and highlights of charts and diagrams. Every gradient pixel costs 1 plus its stops, so the cap bounds the shading cost per pixel. |
| `rect_elements` | 5 | A rectangle expands to a fixed count, so admission counts it before any expansion. |
| `arc_elements` | 5 | An arc expands to at most a line and four quarter-turn curves, so admission counts it before any expansion. |
| `max_curve_segments` | 1,024 | Every curve whose control points lie in the largest block needs at most 887 pieces at the finest tolerance, so no curve a block can show whole is cut short. Only a curve reaching far outside the block is, and admission still bounds its work. |
| `max_disc_sides` | 4,096 | A round join or cap of this many sides is within the finest tolerance for any radius up to about 13 widths of the largest block, and within the default tolerance for any radius a stroke can have. Fewer sides are used when they are enough, and admission charges the count. |
| `max_clip_pieces` | 2 | The block clip turns one segment into at most two, so the memory bound for clipped segments is known before clipping. |
| `min_tolerance_raw` | 16 (1/16 px) | Finer flattening costs more segments and shows no difference at display resolution. |
| `default_tolerance_raw` | 64 (1/4 px) | Smooth at display resolution, with about half the segments of the finest tolerance (the count of pieces grows with the square root of the inverse tolerance). |

**Budget limits.** The defaults are the values in the reference implementation of this revision, and they are proposed starting values. Work is the binding bound: each count limit is a backstop at least five times the largest count in the reference workload corpus, so a list is refused for its work long before a count, except one built to be counted.

| Name | Default | Reason |
|---|---|---|
| `max_ops` | 4,096 | Bounds the per-op setup cost of a list. The largest op count in the reference workload corpus is 800. |
| `max_elements` | 1,048,576 | Bounds what admission and the decoder walk before any other check. The reference corpus reaches about 165,000 elements. |
| `max_op_segments` | 4,194,304 | Bounds the segments one op holds at once, before and after the clip. The reference corpus reaches about 650,000 in one op. A long polyline stroked with round joins, routine for a chart or a map, adds a disc at every join: one of 24,000 points, 3 px wide, is admitted, and is bounded by its work. |
| `max_segments` | 8,388,608 | Bounds the total clip and scan input. The reference corpus reaches 1,461,256 segments. |
| `inline_work` | 16 ms | The most estimated work of one list drawn on the render path: one frame. It is not a cap on a list, which is drawn off the render thread above it. |
| `max_work` | 250 ms | The total ceiling of a list, off the render thread included. |
| `producer_work_per_sec` | 500 ms per second | The rolling work budget of one producer, so resubmitting drawings cannot occupy a core. It is at least `max_work`, so any list that fits the ceiling can pass. Not yet applied by the reference terminal. |
| `max_bytes` | 256 MiB | Bounds the memory one draw holds. The reference corpus reaches about 130 MiB. The charge against the producer's budget share applies as well, so a draw never holds more than that share. |
| `tolerance_raw` | 64 | The tolerance the draw uses. Policy can only make it coarser, and a local setting only finer, never past `min_tolerance_raw`. |

Under the defaults of this revision every list in the reference workload corpus is admitted, and every one is drawn off the render thread: their estimates on the reference core run from about 19 ms to 228 ms.

### Vector drawing frame (type 0x86) {#draw.frame}

This section is part of the experiment profile and is not yet normative. Its values are proposed and may change. In the reference terminal of this revision a frame of type 0x86 renders as escaped text.

A frame of type 0x86 carries one operation on one drawing, which a producer names by an `id` (u32) scoped to that producer. All integers are big endian. Coordinates are raw 24.8 fixed point in an `i32`.

```text
payload = op:u8  id:u32  body
op 1 put     body = place:u8 col:u16 row:u16 cols:u16 rows:u16
                    width_px:u16 height_px:u16 alt:string count:u16 ops
op 2 delete  body = (empty)
op 3 query   body = (empty), id 0
op 4 reply   body = version:u8 (1) max_payload:u32 max_ops:u16
                    max_elements:u16 max_cells_side:u16 max_drawings:u16
                    puts_per_drawing_per_sec:u16 puts_per_document_per_sec:u16
                    max_alt:u16 max_stops:u8 max_side_px:u16
place        0 flow (col and row are 0), 1 grid (anchored at a cell)
string       len:u16 then UTF-8 without control characters
op           tag:u8: 1 fill non-zero, 2 fill even-odd, 3 stroke
             stroke only: width:i32 join:u8 (0 miter, 1 round, 2 bevel)
                          cap:u8 (0 butt, 1 round, 2 square) miter_limit:i32
             then paint, then path
paint        0 solid: r g b a (u8 each, straight alpha)
             1 linear: x0:i32 y0:i32 x1:i32 y1:i32 n:u8 (1 to 4), then n of
                       offset:u16 r g b a
path         n:u16, then n elements, each tag:u8 and its points (x:i32 y:i32):
             0 move (1 point), 1 line (1), 2 quad (2), 3 cubic (3), 4 close (0)
```

- **Put and delete.** A put with an id that is already live **replaces** that drawing whole. A delete removes it. A drawing is never appended to.
- **Strict decoding.** The decoder refuses the whole frame for any value outside its range, any count over its cap, an unknown tag, a stroke width below 1/256 pixel, a miter limit below 1, gradient offsets that decrease, a frame that ends early, or bytes left over. It never clamps. Counts are checked against the bytes that remain before anything is allocated. A refused frame renders as escaped text, as any refused Track 0 frame does. The decode error kinds are `short`, `trailing`, `tag`, `count`, `range`, `size`, `alt` and `value`.
- **Frame caps.** A payload of 1 to 65,536 bytes, at most 4,096 ops, at most 16,384 path elements, at most 4 gradient stops, at most 256 bytes of alternative text, and at most 1,000 by 1,000 cells. These bound the frame. A decoded put is then admitted as a display list under [Admission](#draw.admission).
- **Where it is drawn.** A drawing is drawn only while the alternate screen is active on its layer, for place `grid`, and only when no multiplexer such as tmux or screen is present. Anywhere else the frame renders as escaped text. The terminal forgets every drawing when the alternate screen ends and when the terminal is reset. A producer therefore sends its first frame, and its query, after it has entered the alternate screen, in a later write than the switch itself.
- **Query and reply.** A producer asks what the terminal accepts with a query (op 3, id 0). A terminal that draws vector frames answers with a reply (op 4) of the same type, carrying the layout version and the frame's caps and rate limits. It may lower these numbers and never raises the format caps. A terminal that does not draw vector frames does not answer, and the producer falls back to cells. There is no capability bit or setting name for the frame.
- **Budgets.** A drawing is part of its producer's output and counts against that producer's frame and byte rates ([Resource limits](@/spec/v0/security.md#security.limits)). In addition: at most 64 KiB of payload per frame, 120 puts per drawing per second, 480 puts per document per second and 64 live drawings per document. A put over a rate is dropped whole, and the drawing it would have replaced stays shown. It is not turned into text. The memory a draw holds is admission's `max_bytes`, charged before anything is allocated.
- **No text.** Text is not an op. Labels stay cell text next to the drawing.

## Chart block {#draw.chart}

A chart block is declarative. The producer sends series data and a style; the terminal scales the data, lays the chart out and paints it with its own painter, and sets any label in its own proportional face. The chart has no path language: its only shapes are lines, areas, bars, gridlines, markers and labels, so every loop is bounded by the block's size and the caps below.

**Frame.** A chart arrives as one unsealed frame of type 0x85 with a payload of 1 to 70,000 bytes. The Track 0 parser only bounds and carries the payload, and the terminal parses it within the caps below. Its byte layout is part of the experiment profile and is not yet normative:

```text
cols u16, rows u16            block size in cells
flags u8                      bit 0 smooth, bit 1 fixed y range follows, bit 2 bars
[y_min i32, y_max i32]        when bit 1 is set, with y_min < y_max
hgrid u32                     gridline spacing in data units, 0 for none
vgrid u8                      a vertical gridline every n cells, 0 for none
stops u8, then stops × (pos u8, alpha u8)     fill gradient, top to bottom
series u8, then series × (rgb 3 bytes, width u8, fill u8, points u16, points × i32)
labels u8, then labels × (series u8, point u16, flags u8, text string)
alt string                    shown when the chart is not drawn
```

A string is a u16 length and that many bytes of UTF-8, as in the other Track 0 frames.

**Caps.** Each cap is checked before anything is allocated for what it bounds.

| Cap | Value | Reason |
|---|---|---|
| Block | 1 to 200 cells across, 1 to 24 down | At 2x this is 3,400 × 888 px: about 12 MB charged, under one unsigned producer's share. Wide enough for a terminal, and tall enough for 24 rows. |
| Series | 8 | A legend can name 8 colours. More is a different chart. |
| Points per series | 2,048 | More than the widest block can show. |
| Line width | 1 to 4 px at 1x | Wider lines hide the data. |
| Gradient stops | 4 | Enough for an area fill. |
| Labels | 8, each at most 48 bytes | Text is set in the terminal's face, within the block's width. |
| Alternative text | 512 bytes | Long enough to state the chart's meaning in words. |
| Horizontal gridlines | 32 | A spacing that would make more draws none, so a small spacing cannot multiply the drawing work. Vertical gridlines have no cap of their own: one every `vgrid` cells, at most 200, counted as one operation in all. |
| Drawing operations | 8,192 | 8 series of about 1,000 points fit. The count is defined below. A chart over it shows its alternative text. |

**Drawing operations.** The operation count of a chart is the number of points of all its series, plus the number of series, plus the number of labels, plus the number of horizontal gridlines drawn, plus 1 if `vgrid` is not 0. The horizontal gridlines are found from the value range and `hgrid`:

- The value range `[lo, hi]` is the fixed range when the frame gives one. Otherwise it runs from the smallest to the largest value of all series (0 to 1 when there are no values), widened to include 0 for a bar chart. A range with `hi ≤ lo` becomes `[lo, lo + 1]`.
- When `hgrid` is 0 there are no horizontal gridlines. Otherwise let `first` be the largest multiple of `hgrid` that is at most `lo`. If `⌊(hi - first) / hgrid⌋ + 1` is more than 32, no horizontal gridline is drawn. Otherwise the gridlines are the multiples of `hgrid` from `lo` to `hi`, both included.

**Refusals.** A payload that is not a chart within the caps renders as escaped text, as every failed frame does. Its error kinds are `malformed` (the payload ends early or has bytes left over), `over_cap` (a count, size or string is over its cap, a size is zero, or a fixed range is empty), `text` (a string is not UTF-8 or holds a control character) and `bad_label` (a label names a series or point that does not exist). A chart that parses but is over the operation cap, or whose cost its producer's budget cannot cover, shows its alternative text.

**Budget.** Before anything is drawn, the chart's pixels (4 bytes each) plus 64 bytes for each drawing operation are reserved from the producer's share of the decoded-image budget ([Resource limits](@/spec/v0/security.md#security.limits)). A new cell size reserves again and gives the old reservation back, and dropping the block gives it back. A reservation that is refused shows the alternative text.

**Layout.** A chart is laid out at its own size in cells, within the container's inner width, and cut off at the container's edge. It is never scaled.

**Labels.** Control characters in a label are refused. Default-ignorable and bidirectional code points are shown as visible escapes, as in [Bidi and invisible characters](@/spec/v0/text-runs.md#runs.bidi). In a label that mixes Latin with Cyrillic or Greek, the letters outside Latin are shown as escapes. This is the v0 rule, not the full UTS 39 confusables check: a label in one script, or in a script not mixed with Latin, is shown as sent.

### Charts, the setting and the fallback {#draw.charts-cap}

Charts are a terminal feature, not a granted capability. `charts` has no [capability number](@/spec/v0/transport.md#transport.payloads) and is never granted to a layer ([Track 0 features](@/spec/v0/capabilities.md#caps.track0-features)).

- **On by default.** A terminal that implements the chart block draws charts unless one of the cases below applies.
- **`charts = false`.** The policy key `charts` (default `true`, set only in the user's policy file, [Policy](@/spec/v0/capabilities.md#caps.policy)) turns charts off. With `charts = false`, every chart shows its alternative text.
- **SSH sessions.** A chart from an unsigned producer is not drawn when the layer may be an [SSH session](@/spec/v0/trust.md#trust.possibly-remote), whatever the setting says, as for images. It shows its alternative text.
- **No query.** In this revision a producer cannot ask whether a chart will be drawn. A producer MUST therefore put the chart's meaning in its alternative text. The alternative text is the block's content for copy and search, and it is what the user sees whenever a chart that parsed is not drawn: for any reason above, or because it is over its operation cap or its budget. A chart payload that does not parse renders as escaped text ([Chart block](#draw.chart)).
