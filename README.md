# Lumen Protocol

Lumen is an open protocol for structured terminal content: blocks, rich text runs, GPU-rendered vector drawings, sandboxed inline images, layout, and authenticated events.

Terminals still render a 1970s character grid. Lumen treats a session as a structured document — giving prose, logs, charts, and tool output proportional typography and browser-style layout while keeping legacy PTY apps running untouched.

- **Protocol site:** [lumenprotocol.org](https://lumenprotocol.org)
- **Specification (v0 draft):** [spec/v0/_index.md](spec/v0/_index.md)
- **Reference terminal (Bright):** [brightterm.app](https://brightterm.app) · [Try in Browser](https://try.brightterm.app) · [Signed Releases (macOS, Linux, Windows)](https://github.com/moonbase2090/bright-releases)
- **Client UI library:** [moonbase2090/lunatui](https://github.com/moonbase2090/lunatui)

---

## Core Ideas

- **Blocks, not flat scrollback.** Every command and its output is an addressable block.
- **Rich blocks & vector graphics.** Opt-in headings, real tables, links, sandboxed images, and native GPU vector frames (`lumen-vector-wire`, Track 0 type `0x86`).
- **Grid blocks.** Layout elements with their own `cols × rows` backed by a PTY sized to the block — `vim`, `htop`, `ssh`, and existing TUIs run inside alongside rich blocks in one document.
- **Secure by default.** Untrusted output cannot forge protocol frames; image decoding runs out of process in a sandboxed worker (`lumen-decoder`); resource budgets (`lumen-budget`) cap memory, frames, and rates.
- **Evidence over opinion.** Arm A (sealed-only) and Arm B (Track 0 everywhere with sealed upgrade) were built and compared in [docs/phase-0.5](docs/phase-0.5/decision.md); v0 adopted **Arm B**.

---

## Repository Contents

This repository contains the **open Lumen Protocol specification, conformance vectors, and reference protocol crates**. The **Bright** terminal application is distributed separately at [brightterm.app](https://brightterm.app) and [moonbase2090/bright-releases](https://github.com/moonbase2090/bright-releases).

| Crate | Purpose |
| --- | --- |
| `lumen` | Top-level protocol facade crate |
| `lumen-track0` | Track 0 wire framing, parser, and zero-width / bidi sanitization |
| `lumen-vector-wire` | Zero-dependency wire format encoder/decoder for Track 0 vector frames (`0x86`) |
| `lumen-vector` | Safe vector drawing engine and rasterization primitives |
| `lumen-decoder` | Sandboxed out-of-process PNG, JPEG, and WebP image decoder worker (`lumen-decoder-worker`) |
| `lumen-seal` / `lumen-sealed` | Cryptographic frame sealing and verification for authenticated protocol frames |
| `lumen-holder` | Linux key-holder helper process (`lumen-holder`) for sealed shell sessions |
| `lumen-arm-b` | Chosen v0 Arm B protocol layer (Track 0 rich everywhere + sealed upgrade) |
| `lumen-arm-a` | Phase 0.5 Arm A evidence record (sealed-only) |
| `lumen-budget` | Pooled document, texture, frame-rate, and image resource budget model |
| `lumen-conformance` | Language-neutral conformance vector runner (`conformance/`) |
| `lumen-detector` / `lumen-gates` / `lumen-harness` / `lumen-panes` | Protocol detection, release gate verification, test harness, and multiplexer pane models |

### Quick Build & Conformance Check

```sh
cargo test --workspace
```

To build the sandboxed helper binaries used by Lumen-compatible terminals:

```sh
cargo build --release -p lumen-decoder --bin lumen-decoder-worker
cargo build --release -p lumen-holder --bin lumen-holder   # Linux
```

---

## Specification & Status

- **Protocol Spec:** Lumen Protocol v0 (public draft) in [spec/v0/_index.md](spec/v0/_index.md). Breaking changes are expected while in v0 draft.
- **Phase 0.5 Decision:** Adopted **Arm B** (Track 0 rich everywhere, with sealed upgrade for authenticated capabilities such as OS notifications and sealed shell commands). See [docs/phase-0.5/decision.md](docs/phase-0.5/decision.md).
- **Conformance Vectors:** Language-neutral test vectors live under [conformance/](conformance/) and run via `cargo test -p lumen-conformance`.

---

## Ecosystem

- **Lumen Protocol:** Open specification and reference crates (this repository, [lumenprotocol.org](https://lumenprotocol.org))
- **Bright:** Lumen-native GPU terminal for macOS, Linux, and Windows ([brightterm.app](https://brightterm.app), [bright-releases](https://github.com/moonbase2090/bright-releases))
- **Lunatui:** Rust TUI/widget library with Lumen vector support ([moonbase2090/lunatui](https://github.com/moonbase2090/lunatui))

---

## Security

Please do not open public issues for security vulnerabilities. See [SECURITY.md](SECURITY.md).

## License

Code is dual-licensed under MIT or Apache-2.0, at your option. The Lumen specification is licensed under CC-BY-4.0.
