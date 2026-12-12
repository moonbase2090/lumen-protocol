+++
title = "Grid blocks and PTY sizing"
weight = 70
+++

> Lumen Protocol v0, revision 28 (frozen snapshot). © Moonbase 2090 LLC. Licensed under CC-BY-4.0. Report security issues privately via GitHub private vulnerability reporting or security@lumenprotocol.org.

# Grid blocks and PTY sizing {#grid}

## Layout element {#grid.element}

A grid block has its own cols × rows, like an embedded `pre` element.

## PTY sized to the block {#grid.pty-size}

A command in a grid block runs on a PTY whose winsize is the block's cell size, not the window's.

## Alternate screen {#grid.alt-screen}

An alternate-screen application grows its block to the viewport. On exit, the block collapses back to a static snapshot. Restoring an alternate screen uses an inert snapshot or a sanitised state replay with no OSC 52, OSC 133, OSC 8 or mode side effects. Raw VT bytes are never fed in again.

## Resize {#grid.pty-resize}

Every resize sends SIGWINCH with the block's new cell size. Grid winsize is capped at 1000 cols × 500 rows. Resizes are coalesced, with at most 20 SIGWINCH per second per grid.

## Commands are blocks {#grid.commands}

Each command and its output is a block, not grid scrollback. Boundaries come only from authenticated frames sent by the terminal-owned shell integration, or from the terminal's [unverified boundaries](@/spec/v0/trust.md#trust.unverified-boundaries). OSC 133 inside a grid is visual decoration only: it creates no blocks and no exit status, and `aid` nesting is ignored.

## Grid parser isolation {#grid.parser-isolation}

- In grid mode the parser MUST drop all string-type escapes (DCS, APC, PM, SOS) and all C1 controls, both as raw bytes 0x80–0x9F and as decoded code points U+0080–U+009F (for example UTF-8 `C2 9B`), whichever the parser matches on.
- OSC is limited to a small allowlist (title and colours). OSC 8, OSC 52 and OSC 133 have no protocol effect in grids.
- The only string terminator is ESC `\` (and BEL for allowlisted OSC). Every string, including a dropped DCS/APC/PM/SOS that is being skipped, has a hard cap of 4 KiB. At the cap, the parser enters a skip state that discards bytes until ESC `\` or a grid reset and shows a "string truncated" notice. Parsing never resumes on the tail of a payload.
- The frame introducer is never recognised by grid-mode code. Only the frame layer, outside any grid, looks for it.
- Allowlisted OSC title text is shown only in a labelled app-title field or not at all, and never as the producer name. The window's own title bar, outside the page, counts as the app-title field when the terminal always ends it with the terminal's own name (so the text reads as the program's title and cannot stand in for the name), refuses the whole title when it holds a C0 control or DEL (C1 controls never reach the title: the grid parser drops them first), strips bidirectional controls, and bounds its length. The title never appears in the page, the trust margin or any trust UI.

## Grid sandbox {#grid.sandbox}

VT output inside a grid can never emit Lumen frames, reference images or reach the decoder. The conformance fuzzer feeds every introducer variant (7-bit, 8-bit C1, UTF-8-encoded C1 and string types) at every split position. It requires that no frame is accepted from bytes that lack valid authentication under a held key, and that no bytes of an accepted frame reach the VT parser.

## Grid input handling {#grid.input}

Grid shell input and grid text get the same bidi and invisible-character handling as command text (the command and code text rule of [Bidi and invisible characters](@/spec/v0/text-runs.md#runs.bidi), not the paragraph rule).

## Grid key modes {#grid.key-modes}

A terminal honours the two key modes a program sets in a grid block, so full-screen programs such as editors and pagers see the sequences they ask for.

- **Application cursor keys** (DECCKM, `CSI ? 1 h`; off with `CSI ? 1 l`). While it is on, an unmodified Up, Down, Right, Left, Home or End sends `ESC O A`, `B`, `C`, `D`, `H` or `F`. With a modifier held the key keeps its `CSI 1 ; modifier letter` form in both states, and keys outside this set (Page Up and Page Down, Insert, Delete, the function keys) do not change.
- **Application keypad** (DECKPAM, `ESC =`; off with DECKPNM, `ESC >`). While it is on, keys on the numeric keypad send `ESC O` followed by `p` to `y` for 0 to 9, `j` for `*`, `k` for `+`, `l` for `,`, `m` for `-`, `n` for `.`, `o` for `/`, `X` for `=` and `M` for Enter (`ESC O modifier final` when a modifier is held). While it is off they send the character, or CR for Enter. Keys elsewhere on the keyboard are not keypad keys.
- **Scope.** The modes belong to the program, not to one block: a mode a program set stays set when a rich block separates two grid blocks. A soft reset (`CSI ! p`) and a full reset (`ESC c`) turn both off. Both start off.
- **Not a trust signal.** The modes change only the bytes sent to the program. They draw nothing, and nothing in the trust margin depends on them.
