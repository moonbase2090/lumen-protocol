# The declarative chart block

How Lumen Term draws a chart without cell glyphs: the producer sends series
data and a style, and the terminal does the scaling, layout and drawing. Code is
in `crates/lumen-term/src/chart.rs` (parser, budget, painter, and `Shown`, the
block as the document holds it), the frame type in `crates/lumen-track0`, the
document and layout wiring in `document.rs` and `raster.rs`, and a small helper
in `raster.rs` (`label_mask`) that sets a label in the terminal's own
proportional face. Tests are `crates/lumen-term/tests/chart.rs` (parser, caps,
clipping, budget, bars, timing) and `tests/chart_document.rs` (the block in a
document).

Target: the "Lumen native vector" row of the chart render-modes mockup. Same
44-point series in a 44 x 3 cell block: a smooth anti-aliased line, a vertical
gradient fill under it, one gridline, and a "peak 814" label with a dot marker.

## Wire format (proposal, frame type 0x85)

Big endian; a string is a u16 length and UTF-8 bytes.

```
cols u16, rows u16            block size in cells (1..=200, 1..=24)
flags u8                      bit0 smooth, bit1 fixed y range follows, bit2 bars
[y_min i32, y_max i32]
hgrid u32                     gridline spacing in data units, 0 for none
vgrid u8                      vertical line every n cells, 0 for none
stops u8 (<=4), x (pos u8, alpha u8)         fill gradient, top to bottom
series u8 (<=8), x (rgb 3, width u8 1..4, fill u8, points u16 <=2048, points x i32)
labels u8 (<=8), x (series u8, point u16, flags u8 marker|below, string <=48 bytes)
alt string (<=512 bytes)
```

A frame of type 0x85 carries 1 to 70,000 bytes of this payload; the Track 0
parser only bounds and carries them, and the terminal parses them within the
caps below. The mockup chart is 24 bytes of header, 176 bytes of values and 40 bytes of
label and alt text: about 250 bytes.

## Caps and why

| Cap | Value | Why |
|---|---|---|
| block | 200 x 24 cells | 3400 x 888 px at 2x: 3.0 Mpx, 12 MB charged, under one unsigned producer's share of one pane; wide enough for a terminal, tall enough for 24 rows |
| series | 8 | a legend can name 8 colours; more is a different chart |
| points per series | 2048 | more than the 3400 px width can show anyway |
| ops | 8192 | one op per point, series, label, gridline: 8 series of about 1000 points fit; a chart over it shows its alt text |
| label | 48 bytes, 8 labels | text is the terminal's face and the block's width |
| gridlines | 32 | a spacing that would make more draws none |

## Styles

Lines (straight or smooth), areas (a line with `fill` and gradient stops) and
bars (bit2). Bars stand on the zero line, which is always in view; each point is
a group, and the bars of a group share 80% of its width, side by side, one per
series. A negative value hangs below the line, a zero shows a hairline, and a
bar is never thinner than a pixel. Labels and markers sit on the top of a bar.

## In the document

- A chart frame is a rich block in the unverified container, like an image. In
  a background strip it takes no row.
- The block's content is its alt text. A chart that is switched off, refused or
  over the cap shows that text and nothing else; a payload that is not a chart
  within the caps shows as escaped text, as every failed frame does.
- It is laid out at its own size in cells, in the container's inner width, and
  cut off at the container's edge; it is never scaled.
- The first layout at a cell size reserves the cost from the producer's share;
  a new cell size (zoom) reserves again and gives the old charge back; dropping
  the block gives it back. The picture is drawn once into a held frame (the
  pixels that were charged) and copied on each repaint, until the theme changes.
- The local off-switch is `charts = false` in the policy file. A chart from an
  unsigned producer is not drawn when the terminal may be on an SSH session,
  whatever the setting says, as for images.

## Budget

The pixels (4 bytes each) plus 64 bytes an op are reserved from the producer's
share of `DecodedImageBytes` before anything is drawn (`chart::admit`). A
refusal shows the alt text. The mockup costs 335,184 bytes at 2x. The ledger has
no resource for rasterized area or ops of its own; this spike reuses the
decoded-image pool, and a spec could add a `VectorBytes` resource and a
`chart_ok` item check beside `table_ok`.

## Captures

The mockup row as the painter drew it, from a clean macOS 26.6.2 guest:
`mockup-row-1x.png` (352 x 57 px) and `mockup-row-2x.png` (748 x 111 px) in this
folder. The data is read off the mockup's top row by eye, so the shape is close
to the mockup, not identical.

## Numbers (release build)

| | 1x | 2x |
|---|---|---|
| mockup block | 352 x 57 px | 748 x 111 px |
| paint time, host | about 0.08 ms | about 0.25 ms |
| paint time, clean guest | 0.07 to 0.11 ms | 0.25 to 0.35 ms |
| charged | 83,328 bytes | 335,184 bytes |
| worst admitted chart (200 x 24, 8 filled smooth series of 1000 points) | 3400 x 888 px: median 50.9 ms, p95 51.6 ms, worst 53.0 ms over 31 paints in the guest; 12,589,568 bytes charged |

Beyond the frame (12 MB for the worst chart), working memory is under 100 KB: the value table (at most 64
KB), one y per pixel column (at most 14 KB), and slopes and points per series.

## Pathological input

- Counts over a cap, a count larger than the bytes left, truncation and
  leftover bytes are refused before anything is allocated.
- `i32::MIN` and `i32::MAX` values with a fixed range, and ranges wider than
  the block, are drawn through a clipping canvas: nothing lands outside the
  block (tested by painting into a frame ringed with sentinel pixels).
- A flat series widens its range by one; a gridline spacing that would draw
  more than 32 lines draws none.
- Labels: control characters are refused, default-ignorable and bidi code points
  are escaped, and a label that mixes Latin with Cyrillic or Greek shows the
  non-Latin letters as escapes. **This is the rule for v0, not a stand-in for
  another one.** It is not the full UTS 39 confusables check: it covers the
  scripts whose letters look like Latin ones, and a label in a single script, or
  in one that is not mixed with Latin, is shown as sent. A full check needs the
  confusables table as a pinned dependency or data file; it is a candidate for a
  later revision, not a gate for this block.

## Attack surface

- Parser: about 100 lines, every loop counted from a u8 or u16 that is capped
  before the loop.
- Allocation points: values (at most 64 KB), strings (at most 512 bytes), the
  per-column table, one label mask per label.
- Unbounded loops: none. Paint is O(block pixels x series).
- No file, URL, font, script or colour-management input.
- Unsigned output could use the block inertly, as it does images: it has no
  authority, reads nothing, draws only inside its block with the terminal's
  face, and is a pure function of bytes with a charge. There is no codec, so no
  out-of-process decoder. The gate is bounded-input tests, not a fuzz campaign:
  every cap has a test at the cap and one over it, a count larger than the bytes
  left is refused before an allocation, the clip ring test paints extreme values
  into a frame ringed with sentinel pixels, a timing test paints the worst
  admitted chart beside the same block with one tenth of the points and fails
  when the full series costs several times that paint, and the document tests
  show the alt text for every refusal.

## What maps onto it

| Lunatui chart | Maps | Note |
|---|---|---|
| line | yes | any number of series up to 8 |
| area | yes | `fill` with gradient stops |
| sparkline | yes | one series, no grid, 1 to 3 rows |
| bar | yes | the bars style: one filled rectangle per point and series |
| heatmap | no | a 2-D grid of colour-scaled cells; series are one-dimensional. A separate block that carries a matrix and a colour ramp |
| scatter, uneven x | no | x is the point index, evenly spaced |

Not covered: axis tick labels (only the 8 labels the producer places), log
scales, dashed lines, and a legend.

## Gaps and notes

- `lumen-term` depends on `lumen-budget`, which adds one line to `Cargo.lock`
  and changes the decoder and image-path identities. The two identity fields in
  `release/decoder-ledger.json` and `release/gate-records.txt` are updated to the
  new values and nothing else in them changes, as in earlier dependency changes.
- Series colours are the producer's own, so a series can be low contrast against
  a theme. The grid and label colours come from the theme.
- Not covered: axis tick labels (only the 8 labels the producer places), log
  scales, dashed lines, a legend, heatmaps and uneven x.
