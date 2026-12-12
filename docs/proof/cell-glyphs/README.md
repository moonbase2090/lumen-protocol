# Block, box and braille glyphs on whole pixels

Tested at `1acd42f0d7447a0efb0db4a60cb7874cc2e07b23` in a fresh Ubuntu arm64 VM (Xvfb, 96 and 192 dpi). The later commits add only these files.

- `lumen-term` tests: 86 test binaries ok, 0 failed (`--no-fail-fast`); the decoder release gate test passes.
- `glyphs-*`: the headless renderer's frame for blocks, box lines and braille. `window-*`: a real window at 1x and 2x showing the bars, the wide run of full blocks and braille. `before-` is main, `after-` is this branch.

Pixels in a row of eight cells that are neither the paper nor the full ink (headless, 1x / 2x), before then after:

| Row | before 1x | after 1x | before 2x | after 2x |
| --- | --- | --- | --- | --- |
| full blocks | 128 | 0 | 408 | 0 |
| half blocks | 128 | 0 | 336 | 0 |
| light lines | 128 | 0 | 272 | 0 |
| vertical lines | 304 | 0 | 568 | 0 |
| corners | 224 | 0 | 436 | 0 |
| braille (drawn pixels) | 0 | 144 | 0 | 576 |

The shade blocks and the double-line glyphs still carry partial pixels: shades are drawn at a fixed share on purpose, and dashed and double lines and diagonals stay with the font.
