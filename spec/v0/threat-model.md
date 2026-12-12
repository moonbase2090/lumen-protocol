+++
title = "Threat model and accepted residual risks"
weight = 160
+++

> Lumen Protocol v0, revision 28 (frozen snapshot). © Moonbase 2090 LLC. Licensed under CC-BY-4.0. Report security issues privately via GitHub private vulnerability reporting or security@lumenprotocol.org.

# Threat model and accepted residual risks {#threat}

## Default scope {#threat.scope}

**In scope:**

- Untrusted output, from local or remote programs, including a same-uid process that only writes bytes.
- Spoofing of commands, producers and trust UI.
- Resource exhaustion.
- Parser and decoder exploits.
- Copy and paste deception.

**Out of scope by default:** a process that runs code as the user to attack the terminal, the shell or a key holder (for example by debugging, memory reads or injection). That adversary is in scope only in [hardened mode](@/spec/v0/hardened-mode.md). Also out of scope: root, `CAP_SYS_PTRACE`, and remote root or the local SSH client for anything they can observe.

## Parity rule {#threat.parity}

A finding that needs same-uid code execution is a defect only if it makes Lumen worse than a conventional terminal. An example would be adding a secret, socket or capability that same-uid code could not otherwise get. No Lumen asset may give more than the PTY-write path or the user's own dotfiles already give.

## Threats and mitigations {#threat.table}

| Threat | Mitigation |
|---|---|
| Escape or frame injection from output | Sealed frames only under held per-layer keys; one pipeline; failed frames render inert; grid parser isolation; introducer fuzzing |
| Spoofed commands or trust UI | Command structure, exit status and verified badges only from sealed shell integration; terminal-owned clipped unverified output containers with no visible label or outline, because unverified output carries the same implied risk as output in any terminal; trust margin painted only by the terminal; OSC title never in trust UI; reserved focus-return chord |
| Key exposure | Root key never leaves the terminal; per-layer holders; delivery only over an inherited fd to a listed shell's integration; never in the environment, argv or PTY; non-dumpable, mlocked key pages |
| Replay | AEAD nonce of direction and sequence number; strictly increasing per-layer sequence numbers; no mid-session rekey |
| Forged frame length or framing desync | Header authenticated before the length is used; bounded abort and resume; byte-rate floor; rate pin with user-only restore |
| Copy and paste deception | Visible-only, code-point copy; revision-checked selections; bidi and invisible stripping; confusable flags; paste sanitising and confirmation |
| Malicious images | Sandboxed decoder, input and output limits, reply validation, budgets reserved before allocation, release gates |
| Malicious links | No auto-open; confirmation with the full decoded target; scheme allowlist; mailto filtering |
| Clipboard | Writes only from granted sealed layers with an exact-bytes confirmation; OSC 52 inert; no reads |
| Policy tampering | Owner and mode checks; never read from the current directory, environment, frames or remote hosts |
| Resource exhaustion | Per-item limits, aggregate budgets, a reserved local share and per-producer caps |
| Drawing cost exhaustion (a vector list or chart built to take CPU or memory) | Whole-list admission before anything is drawn, flattened or allocated; checked 128-bit costs where an overflow is a refusal; memory charged to the producer's share before allocation; a list drawn on the render path only when its estimated work fits one frame, larger lists drawn in bands off the render thread with the elapsed time checked against a ceiling before each band; the estimated total over all bands refused up front; a per-producer rolling work budget (proposed); chart caps checked before allocation and its pixels charged to decoded images |
| Hostile numbers in a display list (huge, negative or extreme coordinates, widths and miter limits) | Integer 24.8 fixed point in a bounded range, no floats on the wire, a strict frame decoder that refuses the whole frame and never clamps, flattening and stroke counts known before drawing, and every value checked by its constructor |
| Pixels drawn over trust UI or other content | The block clip is always on; a drawing paints only its own block, inside the unverified container or, for a grid drawing, inside the grid; the trust margin gate covers drawings; a vector frame outside the alternate screen or under a multiplexer renders as escaped text |
| Text or authority smuggled through a picture | No text op in a display list; chart labels are set by the terminal with control characters refused and invisible, bidi and mixed-script letters escaped; no readback; the only reply is the vector frame's fixed-layout capability reply (proposed) |
| A picture that cannot be drawn hides its content | Alt text is required; a decoded block that cannot be drawn shows it, for every admission or cap refusal, a refused charge, an abandoned draw, `charts = false` and SSH sessions; a frame that cannot be decoded, or a vector frame outside where it is drawn, renders as escaped text instead; a refusal is never a partial drawing |
| Terminal reply abuse | Fixed-content reply allowlist, rate limits, no terminal-origin frames on the PTY |
| Side-channel peers | Per-user 0700 directory, one-time token, holder credential checks, staged content committed only by an authenticated PTY marker |
| Remote hosts | No keys over SSH in v0; unsealed output is treated as possibly remote |
| Multiplexers | Text by default; a Lumen-aware multiplexer only through the sealed multiplexer layer |

## Accepted residual risks {#threat.residuals}

The maintainers accepted the following residual effects for v0. They are described only by their effects. Each one is rated Low or Informational, and none gives unverified output any authority.

**Output and display**

- **Theme fingerprinting.** Colour-query replies expose the user's palette, and changes between light and dark themes, to any program that can query the terminal, including programs on remote hosts. This is a privacy effect, not an integrity effect.
- **Reply bytes in line editors.** The fixed bytes of allowed replies and reports can land in a line editor's input after the querying program exits. No CR or LF is ever sent, so nothing runs without the user's action.
- **Reply-format edge cases.** Unusual query forms get no reply or a fixed reply. Some programs that probe the terminal time out and fall back. This is a compatibility cost.
- **Fake prompts after an unverified boundary.** A foreground program can cause an extra unverified boundary and then print text that looks like a prompt. The boundary has no exit status and no verified badge. Printing a lookalike prompt is possible in every terminal.
- **No visible unverified labels.** Inferred boundaries and Track 0 content carry no text label or outline. Unverified output carries the same implied risk as output in any terminal, so a visible label is not required and would be too obstructive. A verified boundary is marked by its exit status and verified badge, which come only from a sealed layer; an inferred boundary has neither. The structural rules of the terminal-owned container (only the terminal opens and closes it, clipping, no overlay or negative margins, and no addressing of other producers' ids) remain the defense against spoofing. This residual is Low.
- **Alternate-screen and reflow placement.** Track 0 placement across alternate-screen changes, resize and reflow is only loosely specified. The content stays clipped inside its container. The one unsealed type drawn on the alternate screen, a vector drawing frame, is drawn only in the grid, from a program that is on the alternate screen and not under a multiplexer; a program can cover its own grid with pixels, as it can with cells, and nothing outside it.
- **Multiplexer passthrough.** With non-default tmux passthrough settings, Track 0 may render in a clipped container instead of as text. It cannot draw over panes.
- **Local-treatment opt-in.** A user who sets `track0.treat_unsealed_as_local` on a profile gets local treatment for remote output launched from that profile. A persistent warning is shown.
- **Pictures that imitate text or interface.** A chart or a vector drawing can draw shapes that look like text, buttons or prompts inside its own block, or a full-screen program's drawing inside its own grid. It cannot draw outside them, carries no authority, and its content is the alt text. Printing look-alike cells is possible in every terminal. This residual is Low.
- **Limit fingerprinting.** The vector frame's capability reply (proposed) tells a program the terminal's drawing limits, which can differ by settings and policy. This is a privacy effect of the same kind as theme fingerprinting. Informational.
- **Work estimate error.** Admission estimates drawing work from counts, and nothing interrupts a draw that is slower than its estimate except the ceiling check between bands. On a machine slower than the reference core, or for an input unlike the reference corpus, an inline draw can hold the render path for longer than a frame, and a banded draw can end past the ceiling by up to one band, or be abandoned at the next band after it. No rule in this revision bounds the sum of the inline draws in one frame. The effect is a slow frame or a late picture, never a picture outside its block or any authority. Low.
- **Signal ambiguity.** `LUMEN=0` means Track 0 only, but some tools may read it as "disabled". The only effect is that such a tool emits no Track 0.

**Availability of sealing**

- **Corrupted frames.** Sealed frames that arrive damaged are rejected, and the layer can fall back to grid mode until the user restores it.
- **Slow shell start.** A shell with heavy startup files may miss the ready window. It then runs as grid plus Track 0, with a notice.
- **Seal channel inherited by a zsh shell's children.** A program the user starts from a sealed zsh shell inherits the shell's end of the seal channel, because zsh cannot mark it close-on-exec. The holder accepts a message only from the shell's own pid and start time, so the program cannot get anything sealed. It can read the holder's reply to the shell, or hold the channel, so that the shell's integration misses frames (the layer then shows less, never more). Any program of the same user can already do worse to its own shell.
- **Sandboxed and user installs.** Sandboxed terminals get no shell integration. In hardened mode, user-space installs get none either, and the root-owned binaries cannot be inspected by the user.

**Local timing and same-user processes**

- Local timing issues, and other processes running as the same user on the user's own machine, are out of scope in default mode, as with existing terminals. Hardened mode narrows them.

**Image path**

- System graphics drivers that the image path uses at run time without linking them are outside the build identity, so a driver update does not re-run the decoder gates. Drivers are at parity with every GPU application, and uploads are size-checked first.

## Independent review {#threat.review}

The specification went through repeated, independent adversarial security reviews. Each review was graded with a fixed severity rubric, and the spec was revised until no Critical, High or Medium findings remained open. Attack details are not published.
