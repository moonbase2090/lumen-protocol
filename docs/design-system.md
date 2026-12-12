# The terminal's design system

The terminal's look is built from named tokens in `crates/lumen-term/src/design.rs`. This note says what the tokens are, the rules every set of values keeps, and which parts of the look use them today.

## Why tokens

The [text runs](../spec/v0/text-runs.md#runs.colour) section of the spec names colours by meaning (`fg`, `muted`, `accent`, `error`) and says the theme maps them to colours. The renderer had one fixed set of colours, named by where they were painted. Tokens name the roles once, so a theme is a choice of values for the same roles, and the floors below can be checked for every theme in one place.

## Colour roles

| Role | Used for |
|---|---|
| `canvas` | The page behind every block |
| `surface` | The background-output strip |
| `sunken` | The background of code |
| `backdrop` | The window behind the panes, which are drawn as cards on it: darker than the canvas in a dark look, a shade off it in a light one |
| `card_edge` | The edge of a card whose pane does not have the focus: the divider's colour in light and dark, black in high contrast, where it is a boundary of its own |
| `field` | The input editor |
| `chrome` | The trust margin: the gutter and the header strip. The built-in palettes set it to the canvas |
| `divider` | The one-pixel line on the right edge of the trust margin's gutter, below the header strip |
| `text` | Body text; the `fg` run token |
| `text_strong` | Headings |
| `text_muted` | Labels, counts and hints; the `muted` run token |
| `chrome_text` | The terminal's own text in the trust margin |
| `accent` | The editor's prompt mark, links and focus; the `accent` run token |
| `error` | Errors and failed exits; the `error` run token |
| `caution` | Caution labels and background-strip counts: a caution, not an error |
| `control_border` | The edge of the input editor and dialog boundaries |
| `notice`, `notice_border` | A toast's box and border |
| `find_match`, `find_current`, `find_text` | The backgrounds of a find match and of the one the user is on, and the text inside either |
| `selection`, `selection_text` | The background of selected text and the one colour its glyphs are drawn in; the pair holds the text floor |
| `ansi[0..16]` | The sixteen ANSI colours of grid blocks |

## Built-in palettes

There are three: **light**, **dark** and **high contrast** (black on white). By default the terminal follows the system's appearance, light or dark, and switches the moment the system does, with no restart. A user can instead fix one palette whatever the system shows. Colour-query replies, when they are turned on, always answer from the palette on screen.

## Floors every palette keeps

The tests in `crates/lumen-term/tests/design.rs` check these for each built-in palette, and `Palette::check` reports each miss.

| | Light and dark | High contrast | A theme file |
|---|---|---|---|
| Text roles on every surface | 4.5:1 | 7:1 | 3:1 |
| ANSI text colours on the canvas and the surface | 3:1 | 4.5:1 | not checked |
| The control border beside it | 3:1 | 3:1 | not checked |
| The margin divider on the canvas | not checked | 3:1 | not checked |

- **Text.** 4.5:1 is WCAG AA for body text. The spec's [visibility rule](../spec/v0/text-runs.md#runs.visible) treats a run under 3:1 as hidden, so a theme file is refused if any of its text falls under that.
- **ANSI.** The black and white slots that sit next to the background by convention are exempt: 7 and 15 on a light palette, 0 on a dark one. The readable one of black and white is at least 4.5:1.
- **Edges.** The edge of the editor uses the control border, so that boundary is always clearly drawn. Rich blocks render without a container outline or trust label.
- **Find.** `find_text` is held to the text floor on both `find_match` and `find_current`. The current match is also drawn with a one-pixel outline in `find_text`, so it stands apart from the others by more than its colour.
- **Margin.** The trust margin has the canvas colour, and a one-pixel divider separates it from the content: subtle in light and dark, at least 3:1 in high contrast. The header strip carries no title and no line under it; the divider runs only down the gutter's right edge. The gutter is four cells wide on a layer whose gutter can hold marks (one with its sealing keys), and two cells wide when it stays empty; either way the text column starts 6 px past its divider. Chrome text in the margin is `chrome_text`, held to the text floor on the canvas like every text role.
- **Sizes.** Every step of the type scale, and every font size a user may choose (8 to 72 px), is over the spec's 6 px floor for a visible run.

## Theme files

A theme file is the small part of TOML a palette needs. It starts from a built-in palette and sets any colour role (the names in the table above) or ANSI colour as a quoted `#rrggbb` value; a role it does not set keeps the base's colour. A `#` starts a comment, on its own line or after a value.

```toml
# A dark theme with a green accent.
base = "dark"          # light, dark or high-contrast; light if not given
accent = "#7ee2a8"
ansi.2 = "#7ee2a8"     # ansi.0 to ansi.15
```

The parse is strict. An unknown key, a key given twice, a value that is not a quoted `#rrggbb` colour, or a line that is not `key = value` refuses the whole file and names the line, because a half-read theme is worse than none. A file over 16 KiB is refused, and so is a theme whose text would be hidden (above).

## Fonts

A user can choose the face and the size of monospace text (grids, code and the editor) and of prose (paragraphs and headings in rich blocks), separately. A face is the bundled one or a font file; a file that is not a font with Latin letters, or is over 32 MiB, is refused. Sizes run from 8 to 72 px. A cell is as wide as the monospace `M`, and a row is tall enough for a line of either face, so prose set larger than the grid is not cut. A change takes effect at once: the cells are measured again and the program's grid is resized to fit the window.

## Type

Runs have a family role (`body`, `heading` or `mono`) and a size step. The type scale is 12, 14, 17, 20 and 24 px at scale 1, with step 0 at 14 px, the body size; each step up is a ratio of about 1.2. Headings default to step 2. Body and mono default to step 0.

In a rich block, a level 1 heading is set at step 3 (24 px), level 2 at step 2 and level 3 at step 1; deeper levels are set as the body. A heading's line is as tall as its face at that size. These steps scale with the prose size the user chooses.

## Spacing

All values are pixels at scale 1 and grow with the render scale.

- **Rich blocks.** A rich block has 4 px of margin above and below it and 6 px of vertical padding above its first line and below its last line, separating it from adjacent rich blocks or grid output without a border or label.
- **Window insets.** The window keeps at least 12 px clear right of the text column and 8 px below the last row, painted in the canvas colour; the scroll bar's 4 px thumb sits in the right inset. The columns and rows a window holds are counted after the insets. In a tab split into panes, each pane keeps its own insets.

## Motion

Only the window's chrome moves, never a pane's content or size. When the focus moves to another pane of the same tab, the accent edge and glow cross-fade from the card it leaves to the card it reaches; when another tab is chosen, the raised segment slides from the tab left to the tab chosen. Each move takes 160 ms, eased out (cubic), drawn a frame at a time for as long as it runs. A split, a close or a new tab changes the set of cards or tabs and is drawn at once, and the program is resized once. When the system asks for less motion (macOS Reduce motion, or GNOME's animations switched off) every move is drawn at once.

## What uses the tokens today

The window is drawn in the palette the theme choice and the system's appearance give. That covers every colour the renderer paints: the canvas, grid text and the ANSI palette, rich blocks, code, headings, the trust margin, the editor and toasts. The editor's prompt mark is drawn in the accent, so the place to type is the one coloured mark in the chrome. Above the cards, under the system's title bar, the tab bar is 36 px tall, lit from above: a gradient from 40% of the `field` colour over the `backdrop` down to the `backdrop`. The tabs sit in it as a segmented control, centred in the window: a container 26 px tall with 4 px corners, a one-pixel `divider` edge and a fill halfway between the canvas and the `backdrop`. The active segment is raised off it, with 2 px corners. Each segment is as wide as its label in the sans face one step down the type scale, plus 14 px either side, between 64 and 220 px; when they do not fit, every segment narrows by the same amount. A tab is labelled with its name, or while no program has named it, with the name of the program in front of its focused pane, as that pane's title row shows it, so a segment is never blank. The active tab is raised: `field` in a light look and 10% of `text` over `field` in a dark one, with a `divider` hairline, and its label in `text`; the others' labels are `text_muted`. A drawn plus in `text_muted` at the bar's right opens a tab, and a press on the bar where there is no tab moves the window. Every pane, one or many, is drawn as a card on the `backdrop`: rounded 8 px corners, 10 px from the window's edges and from the next card, a soft shadow under it, and a 32 px title row in the `field` colour naming the program in front of the pane, with a `divider` line under it. The card's edge is one pixel of `card_edge`; the focused pane's card has an edge of the accent and a soft glow of it, and its title is in `text` where the others' are in `text_muted`. The pane draws inside the edge and below the title row, and that rectangle is the size its program is told. Nothing of the card is drawn inside it but the rounding of its two bottom corners, which falls on the input box's rows, never on the program's grid. A press on a title row focuses its pane and reaches no program; a divider is taken hold of in the gap between two cards. The input box is the card's footer: a `divider` hairline along its top, then a field in the `field` colour, its corners rounded to half its height less 4 px, with a one-pixel edge of `control_border` (leaning to the accent while the window has focus), and "Type a command" in `text_muted` while it is empty. While keys go to a program the field gives way to a chip at the start of the footer, tinted 16% toward the colour of what takes the keys, holding a dot of that colour and the status in `text`.

The renderer's `Theme` (colours by where they are painted) lives in the design module with the palettes. Its fixed `Theme::light` is kept unchanged for the pinned conditions of the pixel evidence, and the default fonts give the same cells and pixels as before, so baselines stay comparable. Neither the palettes, the theme nor the fonts read decoded image pixels, so none of them is part of the image path's build identity, and changing them never moves it.

Not yet drawn from tokens: corner radii, and spacing outside rich blocks and the window insets (the rest of the layout is on the cell grid). The user's theme and font choices are read from the [settings file](phase-1/settings-file.md); there is no in-app picker yet.
