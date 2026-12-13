+++
title = "Decisions and accepted risks"
+++

This page records the decisions the maintainers made that shape Lumen Protocol v0, and the residual risks they accepted. It describes each one by its effect and points to the part of the [specification](@/spec/v0/_index.md) that carries the rule. The specification is the authority: if this page and the specification differ, the specification wins and this page is wrong.

Attack details are not published here, in line with the [threat model](@/spec/v0/threat-model.md). To report a problem, use the [private channels](@/security.md).

A decision is listed here only if the specification already states it. Any entry can be challenged or withdrawn by the maintainers.

## Decisions

Every decision listed here is **Adopted**: the specification follows it.

### Shell integration is the only source of command structure

- **Status:** Adopted.
- **Effect:** Command boundaries and exit status come only from authenticated frames sent by the terminal-owned shell integration, or from the terminal's own unverified boundaries. A program's own output cannot create them.
- **Where:** [Document model](@/spec/v0/document-model.md), [Unverified output](@/spec/v0/trust.md#trust.unverified-boundaries).

### Inert rich output is allowed from any program, powers are not

- **Status:** Adopted.
- **Effect:** Any program can emit the inert block types, which render inside a terminal-owned unverified output container that has no visible label or outline. Rendering inert content is not authority. Command structure and every power stay sealed-only.
- **Where:** [Goals](@/spec/v0/_index.md#goals), [Block types](@/spec/v0/blocks.md), [Unverified output](@/spec/v0/trust.md#trust.track0-scope).

### A full-screen program may draw vector pictures in the grid

- **Status:** Adopted.
- **Effect:** On the alternate screen, with no tmux or screen in between, a vector drawing frame for the grid is drawn in a layer the terminal owns, clipped to the grid. It carries no text and exercises no power, it is held to the admission, rate and memory limits, and it is forgotten when the alternate screen ends or the terminal resets. Every other unsealed type, and a drawing frame anywhere else, still shows as escaped text.
- **Where:** [Alternate screen](@/spec/v0/multiplexers.md#mux.alt-screen).

### Each layer has its own key-holder process

- **Status:** Adopted.
- **Effect:** Keys live in a separate process per layer and reach only the listed shell's integration, over an inherited descriptor. They never appear in the environment, in arguments or on the PTY.
- **Where:** [Sealed layers](@/spec/v0/sealed-layers.md#sealed.requirements).

### Other programs run by the same user are out of scope by default

- **Status:** Adopted, with an optional hardened mode.
- **Effect:** In default mode the model is parity with existing terminals: a process that already runs as the user and attacks the terminal, the shell or a key holder is not defended against. Hardened mode narrows this and is off by default.
- **Where:** [Threat model](@/spec/v0/threat-model.md), [Optional hardened mode](@/spec/v0/hardened-mode.md).

### Hardened mode needs a root-owned install

- **Status:** Adopted, for hardened mode only.
- **Effect:** In hardened mode the terminal and holder binaries are root-owned so the kernel marks them non-dumpable from exec. A user-space install does not get shell integration in hardened mode.
- **Where:** [Optional hardened mode](@/spec/v0/hardened-mode.md#hardened.enable).

### Colour queries get fixed-format replies

- **Status:** Adopted.
- **Effect:** The terminal answers colour queries only in the single query form, from its own theme values with a fixed format, and rate-limits all replies. The privacy effect of these replies is listed under accepted risks below.
- **Where:** [Terminal replies](@/spec/v0/sealed-layers.md#sealed.replies), [Accepted residual risks](@/spec/v0/threat-model.md#threat.residuals).

### Cursor-position queries are answered

- **Status:** Adopted, on by default.
- **Effect:** A program in a grid that asks where the cursor is (`CSI 6 n`) is told the row and column the cursor was at when it asked, as `CSI row ; column R` built from two numbers the terminal parsed. Line editors such as PowerShell's need this to draw. Cursor and colour replies share a limit of eight per PTY read and forty per sliding second. If a read overflows, its last reply slot goes to the newest cursor query. If the sliding window is full, Bright keeps one cursor position and answers when a slot opens, even if the program is waiting silently.
- **Where:** [Terminal replies](@/spec/v0/sealed-layers.md#sealed.replies).

### Device status and primary attributes queries are answered

- **Status:** Adopted, on by default.
- **Effect:** A program in a grid that asks for the device status (`CSI 5 n`) is told `CSI 0 n`, and one that asks for the primary device attributes (`CSI c` or `CSI 0 c`) is told `CSI ? 1 ; 2 c`. Both answers are fixed strings with nothing of the program's in them. Many programs send the attributes query after another query to learn whether that one was answered, and wait for its reply. All of these answers come back in the order they were asked, colour answers included. They share the rate limits of the other replies, and status and attributes answers together are held to at most 8 in any second. Cursor answers are not held to that 8, because PowerShell waits for each one with no time limit and would hang; the spec's rate rule now says so. Secondary attributes, size reports and other queries are still not answered.
- **Where:** [Terminal replies](@/spec/v0/sealed-layers.md#sealed.replies).

### An ignored policy or settings file is shown in the window

- **Status:** Adopted, on by default.
- **Effect:** When the policy file fails its checks, or the settings file or a theme or font file it names cannot be used, the terminal draws a notice in its notification area, ahead of any toast, and the defaults apply. The notice stays while the defaults apply: program output cannot dismiss it or push it out, and it is never drawn in the trust margin. The notice is drawn in full, not cut at three lines as a program's toast is, and a window draws it once: when a tab is split into panes, it is in the pane at the window's top right corner. Until now the text only went to standard error.
- **Where:** [Policy file](@/spec/v0/capabilities.md#caps.policy).

### The input box stays on screen

- **Status:** Adopted. On by default.
- **Effect:** The input box at the bottom of each pane is drawn in every state: at a prompt, while a command runs, while a program reads a password, on the alternate screen and after the program ended. It sits in the footer of the pane's card, under a hairline. While the box takes the keys it is a rounded field with the prompt mark and the text centred in it, and "Type a command" in muted text while it is empty; its edge leans to the accent while the window has focus. When keys go to the program, the field recedes to a dot at the start of the footer, with no field, edge, caret, label or tint, so nothing looks typeable and the bar does not sit like a stray box under a full-screen program. The dot is the accent while keys go to a program, the caution colour while a program reads without echo, and muted once the program has ended. It is drawn from the terminal's own state, never from what a program prints, so a program cannot fake it or hide it. The bar keeps its height in every state, so the program's rows never change size when it recedes, and it no longer shrinks to a bare row of text and comes back at the next prompt. The dot says that a program has the keys and in what way, not which program: the bar draws no text while a program has them.

### Panes are drawn as cards

- **Status:** Adopted. On by default.
- **Effect:** The Lumen maintainers chose to draw every pane, one or many, as a rounded card on the window's backdrop, with even gaps between cards. Each card has a soft shadow, a title row naming the program in front of its pane, and the pane's input box in its footer. The focused card has an edge in the accent and a soft glow of it; the other cards have a quiet edge and a muted title. The reasons: which pane has the keys is plain at a glance, where a two-pixel bar at the top of the focused pane collided with the tab strip; each pane names its program in a place a program cannot write; gaps read more clearly than one-pixel lines on high-density displays; and each pane's input sits with its pane. The card is drawn around a plain rectangle: the program draws in it and is told exactly its size, the shadow and glow fall only in the gaps, the top corners are rounded in the title row and the bottom corners on the input box's rows, so the rounding never falls on a program's text or images. Splitting or closing a pane resizes the program once; the content is never animated. The margin round the cards and the gaps between them take a few cells of the window.

### tmux and screen are post-v0; one multiplexer path exists

- **Status:** Adopted.
- **Effect:** In v0, Track 0 on a layer inside tmux or screen renders as escaped text. The only multiplexer integration is a Lumen-aware multiplexer that uses the sealed multiplexer layer.
- **Where:** [Multiplexers](@/spec/v0/multiplexers.md#mux.tmux-screen), [Lumen-aware multiplexer](@/spec/v0/multiplexers.md#mux.lumen-aware).

### Flatpak, Snap and rootless containers are unsupported in v0

- **Status:** Adopted.
- **Effect:** No Flatpak build is provided. A terminal that detects such an environment creates no keys and shows a notice.
- **Where:** [Platform support](@/spec/v0/platforms.md#platforms.containers).

### Images are on, behind the decoder gates

- **Status:** Adopted. Image testing is complete, and images are on in the build that ships, on Linux and macOS. Windows is unsupported for images in v0 and shows the alt text.
- **Effect:** A build shows images on a platform only when the committed gate records name its decoder and image-path identities, and a change to either identity needs a new record. The setting `images = false` always shows the alt text.
- **Where:** [Images and the decoder](@/spec/v0/images.md#images.unlock), [Conformance gates](@/spec/v0/conformance.md#gate.decoder).

### Image testing is complete, and images are on by default

- **Status:** Adopted on 14 November 2026.
- **Effect:** Image testing is complete for the current decoder and image-path identities, and images are on by default on Linux and macOS. The gate records for the current identities rest on the guarded fuzz runs of earlier builds; the frame parser and image host were not fuzzed. The release criteria no longer have a separate rule for decoder version bumps: a build shows images only when the committed gate records name its identities.
- **Where:** [Images and the decoder](@/spec/v0/images.md#images.unlock), [Release criteria](https://github.com/moonbase2090/lumen-protocol/blob/main/docs/release-criteria.md#decoder-fuzzing).

### Release builds are scanned for personal identifiers

- **Status:** Adopted.
- **Effect:** A finding blocks the release. The allowlist has one entry, the publisher name, matched exactly.
- **Where:** [Release hygiene](@/spec/v0/security.md#security.release).

### A release is refused without clean decoder fuzz evidence

- **Status:** Adopted.
- **Effect:** The release check refuses unless the personal-identifier scan passes and the decoder fuzz ledger is present, records no crash, carries the decoder and image-path build identities of the tree being released, and passes the fuzzing thresholds. A missing input is a refusal. There is no waiver, and the check releases nothing.
- **Where:** [Release criteria](https://github.com/moonbase2090/lumen-protocol/blob/main/docs/release-criteria.md#the-release-check).

### macOS release binaries are signed with the hardened runtime

- **Status:** Adopted.
- **Effect:** The macOS release gates run on terminal and holder binaries that are signed with a Developer ID certificate and the hardened runtime, with no entitlements. A binary that is unsigned, signed ad hoc, or marked debuggable is refused. A missing certificate is a refusal, with no unsigned fallback and no waiver, and the signing job releases nothing.
- **Where:** [Release criteria](https://github.com/moonbase2090/lumen-protocol/blob/main/docs/release-criteria.md#signed-macos-binaries).

## Accepted residual risks

The specification lists the residual effects the maintainers accepted for v0, each rated Low or Informational. None gives unverified output any authority. They are described only by their effects, and the full text is in [Accepted residual risks](@/spec/v0/threat-model.md#threat.residuals). The headings below are the same entries.

**Output and display**

- Theme fingerprinting.
- Reply bytes in line editors.
- Reply-format edge cases.
- Fake prompts after an unverified boundary.
- No visible unverified labels.
- Alternate-screen and reflow placement.
- Multiplexer passthrough.
- Local-treatment opt-in.
- Signal ambiguity.

**Availability of sealing**

- Corrupted frames.
- Slow shell start.
- Sandboxed and user installs.

**Local timing and same-user processes**

- Local timing issues, and other processes running as the same user, in default mode.

**Image path**

- System graphics drivers used at run time without linking are outside the build identity, so a driver update does not re-run the decoder gates.
