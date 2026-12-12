# Conformance vectors

Language-neutral test vectors for the Lumen wire framing and its numeric limits.
Any implementation can run them. The Rust runner is `crates/lumen-conformance`
and runs in the normal workspace tests.

The framing layout the vectors use is the experiment profile (see the detector
crate), not a normative encoding. Update the vectors when the profile changes.

## Files

| File | Covers | Status |
| --- | --- | --- |
| `vectors/framing.json` | Introducers, split-safe detection, failed-header rule, UTF-8 continuation, truncation | run |
| `vectors/limits.json` | Frame size, 4 KiB string cap, 256-byte escaped text, Track 0 type domain separation, and a table of the numeric limits listed in the transport limits section, the security resource-limits table, the budget shares and the Track B side channel, each with its vector or the reason it has none yet | run; table rows marked `pending` have no vector yet; a row with `"covers": "model"` is checked against the budget model only |
| `vectors/budgets.json` | The pooled budgets of the security resource-limits table (blocks, grids, grid cells, scrollback, shaping cache, decoded images, GPU textures) with the local reserve and the producer and unsigned shares, the per-second rates (frames and bytes per producer, patches per block and per document), and the single-item limits (frame size, nesting depth, table, grid size, layers, image size) | run against the budget model, `crates/lumen-budget`; nothing in the terminal calls the model yet |
| `vectors/gates.json` | Track 0 gates G12 (trust margin and editor pixels equal the no-input baseline), G13 (no sealed event, grant, toast or OS notification from unsealed input) and G14 (the VT parser gets exactly the bytes the rules give: none for a frame of an unsealed kind; for a sealed-range frame that does not open, the input after its header, which a PTY write of those bytes would already give; the expected bytes are in the file; visible text has no control character; no frame vanishes). Named hostile inputs plus every frame type byte with seven payloads, each as one read and one byte per read (G12 also in uneven reads of 1 to 7 bytes) | run against the reference terminal with the Arm B layer; the G14 rule that the terminal writes nothing back to the PTY has no vector yet (needs a child process) |
| `vectors/images.json` | The image unlock rule (alt text unless a recorded pass of the decoder gate and the decoder memory gate matches both the decoder identity and the image-path identity on the platform; `images = off` wins; empty and `absent` identities never unlock) and the host-side check of a decoder reply (one frame of exactly width * height * 4 tightly packed bytes, nothing after it, a decline is not a crash) | run against `crates/lumen-decoder`; the reply vectors cover the reply the host accepts, not the decoder's own frame choice or metadata stripping, which the decoder gate exercises with real images |
| `vectors/image-frames.json` | Image start (`0x83`) and image data (`0x84`): boundary sizes, truncated and oversized frames, bad headers, unsupported formats, chunking and reassembly, malformed escapes | run against the Track 0 parser, the frame detector and the image receiver |
| `vectors/vector-admission.txt` | Vector drawing admission: each count limit at its default and one past it, the work limit at lowered values and at its default, the memory limit by the surface, the order in which limits are checked, `rect` and `arc` counted as their expansion, and strokes (each join and cap at the per-op limit, the round disc steps, closed subpaths, and the work of each kind of reach); one vector per line, format in the file's header | run by `crates/lumen-vector/tests/admission_vectors.rs` against `lumen_vector::admission::admit` |
| `vectors/chart-frames.txt` | Chart frames (`0x85`): the Track 0 size bound, every chart cap at its value and one past it, label and alt-text checks, the 8192-operation cap and the unsigned budget share; one vector per line, format in the file's header | run by `crates/lumen-term/tests/chart_vectors.rs` against the Track 0 parser and `lumen_term::chart` |
| `vectors/grid-isolation.json` | Grid parser: C1 and string-escape drop, 4 KiB string cap and skip state | pending: no grid parser exists yet |

## Format

Bytes are written as segments: `{"hex": "1b5f"}` or
`{"fill": "61", "count": 4096}`. A vector's `input` is a list of segments. Each
segment is one read, so a runner feeds them as written, then as one read, then
one byte per read, then split at every position for inputs up to 4 KiB. All
runs must give the same result.

Detector `events` are, in order: `output` (ordinary bytes for the VT parser;
adjacent output is joined), `escaped` (the header of a rejected candidate, shown
as escaped text: the 13 bytes after the introducer, fewer if the stream ends or
an introducer starts among them; adjacent escaped is joined), `frame` (`kind`, `payload`), `rejected` (the
introducer and header of a refused candidate) and `truncated` (payload received
before the stream ended, or before an introducer plus the full tag inside an
unsealed payload, where scanning resumes at that introducer). The stream ends after the last read.

Track 0 vectors give a `kind`, a `payload` and an `expect` of `{"ok": ..}` or
`{"error": ..}` with one of `sealed_kind`, `unknown_kind`, `malformed`,
`not_utf8`, `string_too_long`, `bad_level`, `control`.

## Budget vectors

`budgets.json` has three lists. All sizes are bytes; an amount past 2^53 is a decimal string.

- `ledger_vectors`: a list of `ops` run in order against one document. `reserve` (`resource`, `who`, `amount`, `expect`, optional `tag`), `release` (`tag`) and `used` (`resource`, `expect`). `who` is `local`, `signed:<id>` or `unsigned:<id>`. `expect` is `ok` or the first rule the reservation breaks, in this order: `over_capacity`, `local_reserve`, `producer_share`, `unsigned_share`. `panes` is the number of visible panes under a multiplexer.
- `rate_vectors`: `frame` (`who`, `at_ms`, `bytes`, `expect`) and `patch` (`block`, `at_ms`, `n`, `expect`), each with an optional `count` to repeat it. Windows slide over 1000 ms; a refused amount is not counted; a clock that goes backwards counts as no time passing.
- `item_vectors`: one check each (`frame_size`, `nesting`, `table`, `grid`, `layers`, `image`).

The shares are integers: a quarter of each budget, rounded up, is kept for local use; one producer holds at most half of the rest, rounded down; unsigned producers hold at most a quarter, rounded down, between them, and that quarter divided by the visible panes each. The expected values in the file were worked out from the spec's numbers and not by running the model.

## Image frames

`image-frames.json` has five lists. Lengths are bytes. A size hint or an encoded length parses at any value; the receiver is what refuses one that is out of range, so a readable alt text is not lost with the frame.

- `parse`: a Track 0 `kind` and `payload`, and `expect` of `{"error": ..}` (`malformed`, `not_utf8`, `string_too_long`, `control`, `unknown_kind`, `sealed_kind`) or `{"ok": "image_start"|"image_data"}` with the fields the payload carries. An image start keeps the format byte as a hint. Image data is 1 to 262144 bytes after the id and the offset.
- `detector`: the same `input` / `events` shape as `framing.json`, for image types. A declared payload over 1 MiB is a rejected header. A partial header is escaped text. An introducer followed by the tag inside an image payload ends that frame as truncated.
- `escaped`: a failed frame rendered with `escaped_text`. `body` is the visible text before the byte-count suffix.
- `reassembly`: `steps` run against one receiver. `start` (`id`, `width`, `height`, `length`), `data` (`id`, `offset`, `hex` or `fill`), `fill` (whole image, `total` bytes, `chunk` at a time, `prefix_hex` at the front), `repeat` (that many complete images, ids from `from`), `end`, `receiving` (bytes still in the incomplete image), `held` (queued encoded bytes). Each step's `expect` is `placement` `receiving` or `alt` (with `reason`), `result` `buffered`, `dropped`, `rejected` or `submitted`, and `abandoned` (an id, or null). `submitted` carries `submit` `queued` or `alt`. `gate` is `open` or `locked`. `in_flight_total` 0 keeps finished images queued, which is how the 32 MiB hold is reached.
- `wire`: framed bytes. The detector is run as written, as one read, one byte at a time, and at every split when the input is at most 4 KiB. Only a frame that parses is given to the receiver. `outcome.receiving` is the bytes still held. `outcome.submit` is the last submission, or null when there was none.

A format byte outside 1 to 3 parses. The format of a finished image is the signature of its bytes (PNG, JPEG or WebP); anything else is refused and is not a crash. A malformed frame does not end an image already being received. A start does: the previous incomplete image of that producer ends first and frees its id, so a start that reuses that id is a fresh start, not a duplicate. A data frame with no bytes is malformed at the parser and the incomplete image stays; the `empty-chunk-ends-the-image` reassembly vector hands such a chunk to the receiver directly, which ends the image, as the receiver never trusts its caller to have parsed.

## Running

    cargo test -p lumen-conformance -- --nocapture

The output lists the limits that still have no vector, with the reason.
