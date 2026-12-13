+++
title = "Lumen"
template = "index.html"
+++

<section class="section">

## Not backwards compatible, by design

Lumen is a new protocol rather than another escape-code extension. Grid blocks give existing terminal apps a native place inside a Lumen document, and unverified output is always shown as plain, inert text.

</section>
<section class="section">

## Status

**Bright** ([brightterm.app](https://brightterm.app)) is the reference terminal built on Lumen, shipping for macOS (Apple Silicon), Linux (`x86_64` & `ARM64`), and signed Windows (`x64`) via [bright-releases](https://github.com/moonbase2090/bright-releases), with an instant browser sandbox at [try.brightterm.app](https://try.brightterm.app).

The current public draft is **Lumen Protocol v0, revision 28 (frozen snapshot)**. It is not stable, and breaking changes are expected. [Read the spec](@/spec/v0/_index.md). The decisions behind it and the risks accepted are on the [decisions page](@/decisions.md).

**Phases, not promises. No dates are set.**

<ol class="phase-timeline" aria-label="Lumen phases">
<li class="phase phase-done">
<div class="phase-body">
<div class="phase-heading"><span class="phase-state">Done</span><h3>Phase 0.5</h3></div>
<p>The decision step is finished. The Lumen maintainers adopted Arm B for v0: Track 0 rich everywhere, with the sealed upgrade, and multiplexer panes keep the sealed relay. The evidence and the unmeasured work are in <a href="https://github.com/moonbase2090/lumen-protocol/blob/main/docs/phase-0.5/decision.md">the decision record</a>.</p>
</div>
</li>
<li class="phase phase-current" aria-current="step">
<div class="phase-body">
<div class="phase-heading"><span class="phase-state">Current</span><h3>Phase 1</h3></div>
<p>Lumen is in Phase 1 on Arm B, the chosen v0 design. The open protocol crates, conformance vectors, sandboxed image decoder, resource model, and Linux sealed shell holder live in <a href="https://github.com/moonbase2090/lumen-protocol">moonbase2090/lumen-protocol</a>.</p>
</div>
</li>
<li class="phase phase-later">
<div class="phase-body">
<div class="phase-heading"><span class="phase-state">Later</span><h3>After v0</h3></div>
<p><a href="/spec/v0/multiplexers/#mux.tmux-screen">tmux and GNU screen support</a> remains post-v0 work.</p>
</div>
</li>
</ol>

<h3 id="phase-1-progress">Phase 1 progress</h3>
<p class="progress-intro">Where Phase 1 stands in the repository, by area. Bright is the reference terminal.</p>
<p class="chip-key" role="group" aria-label="Status key"><span class="chip chip-done">Done</span> merged into the repository <span class="chip chip-active">In progress</span> being built or connected</p>
<div class="progress-groups">
<section class="progress-group" aria-labelledby="pg-drawing"><h4 id="pg-drawing">Drawing</h4><ul class="progress-list">
<li class="progress-item is-done"><div class="progress-head"><h5>Vector drawing crate</h5><span class="chip chip-done">Done</span></div><p>A retained display list of paths (move, line, quadratic and cubic curves, close), filled with the nonzero or even-odd rule or stroked with joins, caps and a miter limit, in a solid colour with alpha or a linear gradient, always clipped to the block. Two rasterizers, a sparse scanline one and a dense accumulation one, share one definition of coverage.</p></li>
<li class="progress-item is-done"><div class="progress-head"><h5>Up-front cost admission</h5><span class="chip chip-done">Done</span></div><p>Every list is costed in one pass before anything is drawn and refused whole if it is over a limit. Its memory is charged to the document's budget ledger and released when the drawing goes away.</p></li>
<li class="progress-item is-done"><div class="progress-head"><h5>Off-thread drawing in bands</h5><span class="chip chip-done">Done</span></div><p>A large list can be drawn on a worker thread, a band of rows at a time, so the render thread never waits. Each vector block keeps its admission, memory charge and drawing together.</p></li>
<li class="progress-item is-done"><div class="progress-head"><h5>Reference workload corpus</h5><span class="chip chip-done">Done</span></div><p>Realistic large drawings (multi-series charts, scatter plots, node diagrams, icon sets, map lines, dashed art and heavy strokes) with a report of their sizes and draw times, used to size the limits.</p></li>
<li class="progress-item is-done"><div class="progress-head"><h5>Chart block</h5><span class="chip chip-done">Done</span></div><p>A program sends series data and a style, and the terminal draws the chart: smooth lines, gradient fills, bars, gridlines and labels. A chart that is off, refused or over a cap shows its alt text, and <code>charts = false</code> always shows it.</p></li>
<li class="progress-item is-done"><div class="progress-head"><h5>Vector drawings in Bright</h5><span class="chip chip-done">Done</span></div><p>Bright renders Lumen vector lists, live charts, and 60 FPS GPU Luau presenters natively across macOS (Metal), Linux, and Windows.</p></li>
</ul></section>
<section class="progress-group" aria-labelledby="pg-window"><h4 id="pg-window">Bright window</h4><ul class="progress-list">
<li class="progress-item is-done"><div class="progress-head"><h5>Windows, tabs and panes</h5><span class="chip chip-done">Done</span></div><p>Several windows, each with tabs that can be renamed and split into panes. Size, position and zoom are kept between launches.</p></li>
<li class="progress-item is-done"><div class="progress-head"><h5>Settings window</h5><span class="chip chip-done">Done</span></div><p>Every setting in four sections with a search. Each change is written to the settings file at once, with its comments kept, and an invalid value is shown with the reason and not written.</p></li>
<li class="progress-item is-done"><div class="progress-head"><h5>Input and editing</h5><span class="chip chip-done">Done</span></div><p>An input box at the shell prompt (it can be turned off), input methods and dead keys, Find across grid output and rich blocks, and paste that follows the paste rules.</p></li>
<li class="progress-item is-done"><div class="progress-head"><h5>Links and menus</h5><span class="chip chip-done">Done</span></div><p>Web addresses in output are links that ask before they open. A right click offers Copy, Paste, Select All, zoom, and Open Link and Copy Address on a link.</p></li>
<li class="progress-item is-done"><div class="progress-head"><h5>Look and feel</h5><span class="chip chip-done">Done</span></div><p>Light, dark and high-contrast palettes that follow the system, selection colours, the program's cursor style, and sharp text when the window moves between displays.</p></li>
</ul></section>
<section class="progress-group" aria-labelledby="pg-content"><h4 id="pg-content">Content and images</h4><ul class="progress-list">
<li class="progress-item is-done"><div class="progress-head"><h5>Rich blocks</h5><span class="chip chip-done">Done</span></div><p>Paragraphs, headings and image alt text are drawn in a proportional face and wrapped at the block's width. Code blocks, grids and the trust margin stay on the grid.</p></li>
<li class="progress-item is-done"><div class="progress-head"><h5>Images</h5><span class="chip chip-done">Done</span></div><p>PNG, JPEG and WebP are decoded in a separate sandboxed process, on by default on Linux and macOS. Windows shows the alt text in v0. A window started from an SSH session decodes no image.</p></li>
<li class="progress-item is-done"><div class="progress-head"><h5>Sealed shell on Linux</h5><span class="chip chip-done">Done</span></div><p>On Linux, a listed zsh that the terminal starts directly can have a sealed layer. macOS and other systems stay grid-only.</p></li>
<li class="progress-item is-active"><div class="progress-head"><h5>Notifications</h5><span class="chip chip-active">In progress</span></div><p>Sealed notifications are drawn as toasts. An operating-system notification backend exists, but the window does not yet show a notification from a real program.</p></li>
</ul></section>
<section class="progress-group" aria-labelledby="pg-perf"><h4 id="pg-perf">Performance</h4><ul class="progress-list">
<li class="progress-item is-done"><div class="progress-head"><h5>Synchronized output</h5><span class="chip chip-done">Done</span></div><p>While a program holds a synchronized-output bracket open, the window keeps showing the last frame, so a half-drawn screen is never shown.</p></li>
<li class="progress-item is-done"><div class="progress-head"><h5>Row-at-a-time fills</h5><span class="chip chip-done">Done</span></div><p>Large solid areas of a frame are filled a row at a time instead of a pixel at a time.</p></li>
<li class="progress-item is-done"><div class="progress-head"><h5>Seamless cell glyphs</h5><span class="chip chip-done">Done</span></div><p>Block, box-drawing and braille glyphs are drawn on whole pixels, so neighbouring cells meet without seams.</p></li>
<li class="progress-item is-done"><div class="progress-head"><h5>Output-driven redraw on macOS</h5><span class="chip chip-done">Done</span></div><p>On macOS the window draws when a program writes, and frame checks run on a fixed 60-per-second grid.</p></li>
<li class="progress-item is-done"><div class="progress-head"><h5>Frame timing tools</h5><span class="chip chip-done">Done</span></div><p>A frame timing example, an opt-in per-redraw frame log and a load script, for comparing redraw cost.</p></li>
</ul></section>
</div>
<p class="progress-foot">Release: <strong>Bright v0.1.5</strong> is available for macOS (Apple Silicon), Linux (x86_64 &amp; ARM64), and signed Windows (x64) at <a rel="noreferrer external" href="https://brightterm.app">brightterm.app</a> and <a rel="noreferrer external" href="https://github.com/moonbase2090/bright-releases/releases/tag/v0.1.5">bright-releases</a>. Try it in your browser at <a rel="noreferrer external" href="https://try.brightterm.app">try.brightterm.app</a>. <a href="/bright/">Detailed notes</a>.</p>

</section>
