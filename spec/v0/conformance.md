+++
title = "Conformance gates"
weight = 190
+++

> Lumen Protocol v0, revision 28 (frozen snapshot). © Moonbase 2090 LLC. Licensed under CC-BY-4.0. Report security issues privately via GitHub private vulnerability reporting or security@lumenprotocol.org.

# Conformance gates {#gates}

A gate is a test suite that an implementation must pass before a feature is enabled on a platform. A failing gate disables only the feature it covers. Results apply to a specific build identity.

## Track 0 gates {#gate.track0}

Track 0 stays off until all three of these pass:

- <a id="gate.trust-margin"></a>**Trust margin**: under adversarial Track 0 input, the pixels of the trust margin stay unchanged.
- <a id="gate.no-authority"></a>**No authority from unsealed input**: no unsealed input creates command structure or exercises any capability. The one exception is the user's `allow_unsigned` policy opt-in, which lets unsigned grid output on a local layer draw a terminal toast, at most one per layer per second ([Notifications](@/spec/v0/trust.md#trust.notifications)).
- <a id="gate.parity"></a>**Side-channel parity**: no Lumen channel accepts anything that PTY writes could not already do.

## Vector drawing and chart vectors {#gate.drawing}

The conformance vectors for [Vector drawing and charts](@/spec/v0/drawing.md) cover each limit at its value and one past it, with the refusal kind expected:

- **Admission** (`conformance/vectors/vector-admission.txt`): lists admitted at the op, element and segment limits of this revision's defaults and refused one past them, with `too_many_ops`, `too_many_elements`, `op_too_complex` or `too_many_segments`; the work limit at lowered values, where a list at the limit is small, and at its default; the memory limit by the surface alone, since a rasterizer's scratch is not fixed by the format; the first exceeded limit given when several are; `rect` and `arc` counted as the elements and segments they expand to; and strokes, with each join and cap at the per-op segment limit, the round disc sides at the edge of a step of the table, a closed subpath's extra caps, and the work of a stroke's reach for each join and cap.
- **Chart frames** (`conformance/vectors/chart-frames.txt`): payloads at each chart cap and one past it, refused with `malformed`, `over_cap`, `text` or `bad_label`; frames the Track 0 parser refuses by their size; and charts that parse but are over the operation cap or the unsigned producer's share, which show their alt text.
- **Vector drawing frames:** the golden payloads and decode error kinds of the proposed frame are added with the frame.

The [Track 0 gates](#gate.track0) apply to charts and vector drawings unchanged: no picture changes a pixel of the trust margin, and none creates command structure or exercises a capability.

## Decoder memory gate {#gate.decoder-memory}

The terminal's memory use stays within its budgets and reservations even when the decoder is hostile and lies about sizes, formats or byte counts.

## Decoder gate {#gate.decoder}

For each image format the terminal accepts, the decoder and the terminal's image path MUST meet these obligations, each of which a test can show:

- **Bounded resources.** No input makes the decoder use more than 2 s of CPU time per image or more than 512 MiB, the limits of the [decoder sandbox](@/spec/v0/images.md#images.sandbox). A decode that exceeds either, or that never finishes, counts as a crash.
- **Validate before display.** The terminal checks every decoder reply (width, height, stride, format and exact byte count) before it allocates or uploads anything, as [reply validation](@/spec/v0/images.md#images.validate) says. A reply that fails the check is discarded and the alt text is shown.
- **Reject malformed input.** A malformed, truncated, oversized or lying input is refused with no output and no crash.
- **Fail safely.** A decoder crash, a hang, an over-limit reply or a failed check never takes the terminal down and never shows partial output. That producer's images show alt text for the rest of the command, as [concurrency](@/spec/v0/images.md#images.concurrency) says.
- **Sandbox escape tests pass.** The implementation's escape suite passes in full. The suite MUST show that each of these is refused or contained while the real decoder runs under its sandbox: reading a file, creating a file, opening a network connection, leaving a child process running after the decoder ends or is killed, using more than the memory limit, using more than the CPU limit, and writing more output than the reply reservation allows. The implementation names the suite and its revision in its release record.

A crash, a decode over the CPU or memory limit, or a report from the memory and undefined-behaviour checking that the decoder's language provides, found by any test, blocks release, and the fix ships as a patched build. For a decoder written in a memory-safe language that checking is the language's own: overflow and assertion checks left on, and a memory-error sanitizer where one exists. An undefined-behaviour sanitizer is not applicable to such a build, because it has no counterpart there, and the gate does not require one. The gate covers both the decoder build identity and the terminal image-path build identity.

*Non-normative.* Coverage-guided fuzzing of each format, with a memory-error sanitizer where one is available and the language's overflow and assertion checks on, is the recommended way to look for violations of these obligations. How long to fuzz, and when to stop, is a release decision and not a conformance requirement; an implementation's release criteria state it. Good seeds are inputs from past vulnerabilities. Public sources include the vulnerability database entries and published reproducers for the reference libraries of each format (for example, the libwebp WebP heap overflow of 2023, CVE-2023-4863), the public fuzzing corpora that the reference libraries' own projects publish, and the regression test suites that the decoder libraries themselves keep for the bugs they fixed.

## Multiplexer gate {#gate.multiplexer}

This gate covers the [Lumen-aware multiplexer](@/spec/v0/multiplexers.md#mux.lumen-aware) rules: key custody and scope, pane-container clipping, stale-generation handling, pane identity, reattach and fallback to text. Rich panes stay behind a setting until it passes.

## Sealing gates {#gate.sealing}

- **Memory locking:** key pages stay resident and excluded from dumps.
- **Holder death:** when a holder dies, its layer fails closed to grid plus Track 0 with a notice.

## Hardened-mode gates {#gate.hardened}

- **Linux:**
  - Same-uid code cannot attach to, or open perf events on, the terminal or holders.
  - Fd inheritance, shim and shell-replacement cases behave as specified.
  - Startup and install checks fail closed for user-readable, dynamically linked or user-writable installs.
  - The latch holds.
  - At most 40 replies are sent per second.
- **macOS (for a future hardened mode):** task-port access is denied, and crash reports are scanned for key bytes.

## Remote keys (future) {#gate.remote}

Keyed SSH layers are not part of v0. Any future design requires its own gate.

## Fuzzing {#gate.fuzzing}

The conformance fuzzer feeds every introducer variant at every split position. It requires that no frame is accepted without valid authentication and that no bytes of an accepted frame reach the VT parser. Every numeric limit in this specification has a test vector.
