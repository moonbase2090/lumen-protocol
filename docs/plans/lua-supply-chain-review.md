# Supply-chain review for the Lua work

A written review that comes before any `Cargo.lock` or `deny.toml` change for scripting in Bright. It has four parts: a checklist every pull request that changes either file must satisfy, a review of the candidate Lua runtimes against it, how the exact-revision pins for Lunatui and Graphite fit `deny.toml`, and the plan for the decoder build identities when the lockfile changes.

**Status of this document.** Reading only. Nothing here was built, run or resolved: no `cargo build`, no `cargo tree`, no lockfile edit. The one exception is that the two appendix scripts were each run once against the current lockfile to check that they work (the terminal record on `aarch64-apple-darwin` has 242 lines); that output is not part of this document. Everything about a candidate comes from the crates.io registry (metadata, dependency lists, published `.crate` files, whose SHA-256 was compared with the registry checksum), from the source in those files, from the public Lunatui and Graphite repositories, and from this repository. Registry facts are as of 2026-11-29. The "new packages" lists are by crate name against the current `Cargo.lock`; the first pull request that adds a dependency must replace them with the resolved graph (`cargo tree --locked`). Counts of `unsafe` are counts of the word in non-test source files: they say how much unsafe code there is, not whether it is sound.

## What the repository does today

| Control | What it does | What it does not do |
|---|---|---|
| `cargo deny check` (`deny` job) | Licenses from an allow list (`MIT`, `Apache-2.0`, `Unicode-3.0`, `Zlib`, `BSD-3-Clause`, `ISC`), yanked crates denied, unknown registries and unknown git sources denied, wildcard versions denied, duplicate versions warned. One git source is allowed: the Prismattyc repository. | It does not pin a revision. `allow-git` matches a repository, not a commit. |
| `cargo vet --locked` (`supply-chain` job) | Every third-party package is covered by an audit or by an exemption. Today all of them are exemptions and none is an audit (see [the dependency audit](../phase-1/dependency-audit.md)). Importing other projects' audits is not done, because their files carry email addresses. | An exemption is the backlog, not evidence. |
| `scripts/unsafe-report.py check` | Per-package unsafe counts for the root crates of three paths (Frame, Key, Parser) are compared with `docs/phase-1/unsafe-report.json`. Any new package, version or count fails the job until the file is regenerated and the diff is read. | It counts; it does not judge. |
| Decoder identity gate | Two build identities (decoder, image path) hash the listed sources, the crate manifests and the whole `Cargo.lock`. Records in `release/` carry them. See part 4. | It treats every lockfile change as a change to the decoder. |
| `--locked` everywhere | CI builds with `--locked`, so the lockfile is what is reviewed. | |

The `supply-chain` check is advisory until a maintainer makes it required; `deny` is required.

## 1. Checklist for any pull request that changes `Cargo.lock` or `deny.toml`

The pull request is a trunk change. It records, in the pull request thread, an explicit decision to change the dependencies, contains nothing unrelated to the dependency change, and its Proof names the head. A reviewer repeats every check below from the diff and the registry, not from the author's summary.

**A. Scope and inventory**

1. The description lists every package added, removed and changed, from `git diff origin/main -- Cargo.lock`, as name, old version, new version, source, and for each added package and each package whose features changed, the enabled feature set from `cargo tree --locked -e features`. The reviewer recomputes the list. Removals and version moves nobody asked for are explained or reverted.
2. Only these sources appear: the crates.io registry and the allowed git repositories (part 3). No `[patch]`, no `path` dependency outside the repository, no other registry, no `git` dependency that names a branch or tag.
3. New dependencies are declared with the narrowest version requirement that works, `default-features = false`, and only the features that are used. A feature that turns on a JIT, a network, file or process capability, or an optional heavy dependency is named and justified or left off.
4. Dependency edges are only in the crate that uses them. A dependency of the script host does not appear in the manifest of `lumen-decoder`, `lumen-holder`, `lumen-seal`, `lumen-sealed` or `lumen-detector`.

**B. Registry checksums and identity of each new crate**

5. For every added registry package the lock `checksum` equals the registry's checksum for that exact name and version, and equals the SHA-256 of the `.crate` file downloaded from the registry. The procedure is in the appendix; the output goes into the Proof. A mismatch, or a package with no checksum, stops the review.
6. No added version is yanked. The owners and repository named in the registry match the project's real repository. A crate with few downloads, few versions, a first release in the last months or a single maintainer is flagged, and the pull request says why it is acceptable.
7. The package name is not one letter, hyphen or underscore away from a well-known crate it could be impersonating.

**C. What each new package can do** (read from the published source, not from the README)

8. Build-time execution: a `build.rs` or other `build =` target, a `proc-macro` crate, or a `-src` crate that is driven by a build script. For each, what it reads (environment, files), what programs it runs and whether it touches the network. Build-time network access or a download of source is a stop. Compiling vendored C or C++ through the `cc` crate is allowed only when the vendored source's name, version and license are recorded (item 12).
9. Unsafe and foreign code: the number of `unsafe` tokens and files, `extern "C"` blocks, vendored C or C++ files, and whether the crate carries `#![forbid(unsafe_code)]` or `#![deny(unsafe_code)]`.
10. Ambient authority in non-test code: `std::fs`, `std::net`, `std::process`, `std::env`. Where the crate is a script runtime, which of these are reachable from the script (standard libraries enabled) and how each is switched off.
11. The version requirement of every package it pulls in, and which of them are already in the lockfile at a compatible version. A second copy of a crate already present is listed (`multiple-versions` only warns).
12. Licenses: the crate's SPDX expression and the license of any vendored source. A license outside the allow list is not added to the global list. Use a per-crate `exceptions` entry in `deny.toml` and name the crate and the reason.

**D. `deny.toml`**

13. A change to `deny.toml` is its own commit with its own explanation. Allowed forms: one `[sources] allow-git` entry per repository (exact URL), one `[licenses] exceptions` entry per crate, one `[advisories] ignore` entry with an advisory id, the crate it applies to, the reason and a date to look again. Not allowed: `allow-org`, `allow-registry` additions, a global license added to `allow`, wildcard bans, loosening `unknown-git`, `unknown-registry` or `yanked`.
14. `cargo deny check` passes at the head and the Proof shows the run. Advisories are checked against a database fetched on the day; the Proof names the day.

**E. `cargo vet`**

15. Every new package is covered. A package that **executes script, compiles foreign code or is the foreign code** (the runtime, its `-sys` crate and its `-src` crate) is covered by an audit in `supply-chain/audits.toml` that says what was read and at which version. It is not covered by an exemption. Exemptions are for build helpers and small utilities that carry no authority, and each is listed by name in the description. Audits carry no personal name or email.

**F. Unsafe report**

16. `scripts/unsafe-report.py write` is run and the diff of `docs/phase-1/unsafe-report.json` is read line by line in the review. The script host gets its own path, with the script host crate as its root, so its closure is counted separately from the terminal's.

**G. Identity and release records**

17. The pull request follows the identity plan in part 4: the verified unchanged-build evidence it requires, the recomputed identities, the two `release/` files, and `release_gate` passing.

**H. Proof**

18. At the head, on a clean machine, with `--locked`: `cargo deny check`, `cargo vet --locked`, `scripts/unsafe-report.py check`, `cargo test --locked --no-fail-fast` (the whole workspace), and the release gate test. The Proof names the head.
19. After merge nothing floats: no tool opens automatic update pull requests for these dependencies, and `cargo update` is never run without `-p NAME --precise VERSION`.

## 2. The candidate runtimes against the checklist

Candidates are those named for the spikes. All are MIT. Counts are for the non-test source of the published crate; `unsafe` is the word count.

### Summary

| Candidate | Kind | First release / last release | Downloads | Own `unsafe` | Build-time C compile | Notes for the checklist |
|---|---|---|---|---|---|---|
| `mlua` 0.12.3 with `luau0-src` 0.24.1 (Luau 0.748) | Binding to a C++ VM | 2019 / 2026-11-22 | 9.5 million | 576 in `mlua`, 516 in `mlua-sys` | Yes: 245 C/C++ files compiled with `cc` | Best used, richest sandbox surface; largest foreign-code review |
| `mlua` 0.12.3 with `lua-src` 551.1.1 (one crate that carries Lua 5.1 to 5.5; a version feature such as `lua54` plus `vendored` picks which) | Binding to a C VM | as above | as above | as above | Yes: 284 C/C++ files compiled with `cc` | Same, plus the stock C standard libraries must be switched off |
| `piccolo` 0.3.3 | Pure Rust, Lua 5.4-style | 2023 / 2024-06-16 | 105 thousand | 22 in `piccolo`, 127 in `gc-arena` 0.5.3 | No | Stale for 17 months; pins old `hashbrown` 0.14, `rand` 0.8 |
| `lunita` 0.1.2 | Pure Rust, on `gc-arena` 0.7 | 2026-10-13 / 2026-10-14 | 454 | 24 in `lunita`; 176 in `gc-arena` 0.7.0 | No | Three versions, one repository owner, six weeks old |
| `luars` 0.26.3 | Pure Rust | 2026-01-30 / 2026-09-09 | 94 thousand | 249 in 28 files | No | Brings `chrono` and a proc-macro crate; standard libraries use `fs`, `process`, `env` |
| `omnilua` 0.7.6 | Pure Rust, split into eight crates | 2026-06-13 / 2026-11-28 | 15 thousand | 9 in `omnilua`; 16 in `lua-gc`; 5 in `lua-vm`; 5 in `lua-stdlib`; 1 in `lua-types` | No | Default features turn on `io`, `os`, `package`, `debug`; all eight crates are from one author and one repository |

Every `.crate` file listed in the appendix matched the registry checksum. None of the crates named in this part (candidates, helpers and the `mlua` dependencies other than `lua-code` and `lua-lex`) has an entry in the RustSec advisory database as of this review, from a query of the database repository by crate name; `cargo deny` must repeat it at the pin. `ttf-parser`, which Lunatui's closure contains, has one (part 3).

### `mlua` with a vendored C or C++ VM (S2)

- **Closure by name, against the current lock.** `mlua` adds `mlua-sys`, `bstr`, `either`, `maybe-dangling`, `num-traits`, `parking_lot` (with `lock_api`, `parking_lot_core`, `scopeguard`) and `rustc-hash`, plus `luau0-src` or `lua-src`. Already present: `libc`, `cc`, `cfg-if`, `pkg-config`, `memchr`, `smallvec`. Optional and left off: `serde` (`serialize`), `anyhow`, `futures-util` (`async`), `inventory`/`mlua_derive` (`macros`), and every dev dependency. About a dozen new packages, all from well-known authors except `maybe-dangling` and `mlua-sys`/`luau0-src`/`lua-src`, which belong to the `mlua` project.
- **Build time.** The C and C++ sources are published inside `luau0-src` and `lua-src`, and are compiled by the `cc` crate when `mlua-sys` is built (`mlua-sys` has a `build/` directory with its own build logic; it reads environment variables; no download, network or process call was found in it). The build needs a C++ toolchain for Luau. That is a new requirement on every Bright build and on every packaging runner; the first pull request must say so and CI must provide it. Features to keep off: `luajit` and `luajit52` (a JIT needs writable executable memory), `luau-jit` (native code generation), `module`, and a stock Lua variant needs both a version feature (for example `lua54`) and `vendored`. Without `vendored`, `mlua-sys` looks for a Lua already installed on the machine through `pkg-config`, which a shipped build must not do. `vendored` also makes both `lua-src` and `luajit-src` build dependencies, so `luajit-src` is in the lockfile even though its C sources are only compiled when a LuaJIT feature is on; it is a package the checklist covers like the others. Luau needs only `luau`, which brings `luau0-src`.
- **Foreign code.** Luau (about 245 files) or Lua (about 284 files) is inside Bright's process unless the script host is its own process. A memory-safety bug in the VM is a bug in whatever process hosts it. The decoder worker's pattern (separate process, sandbox, memory cap) is the control; that choice belongs to the architecture decision, and this review only records that it changes what the checklist is protecting.
- **Limits and authority in the API.** `set_memory_limit`, `used_memory`, `set_interrupt` (Luau), a `sandbox` mode (Luau), `set_compiler`, and selection of standard libraries (`StdLib`, including none). The spike must show that `io`, `os`, `package`, `debug`, `load` of bytecode and `string.dump` are not reachable, not assume it. Side-effect code in `mlua` itself (`std::net`, `std::process`, `std::fs`) is in error and userdata helpers and examples; none of it is exposed to scripts unless the program registers it.
- **Unsafe.** About 1,100 `unsafe` tokens across the binding and the sys layer, expected for an FFI binding. The audit entry must name what was read: the allocator hook, the userdata and callback boundaries and the panic/error boundary.
- **Checklist items that need action.** 8 (C++ toolchain and `cc` behaviour), 9 (vendored source version: Luau 0.748, Lua 5.5.1), 15 (audits, not exemptions, for `mlua`, `mlua-sys`, `luau0-src` or `lua-src`), 16 (a new unsafe-report path).

### `piccolo` (S3)

- Pure Rust, no build scripts, no C. Fuel accounting (`Fuel`) interrupts a running script; allocation is counted (`total_allocation`) but no hard memory cap was found by name search; standard libraries are loaded one by one (`load_io` and friends), so a script gets only what the host loads.
- Closure by name: `gc-arena` 0.5.3 (the garbage collector, 127 `unsafe` tokens in 14 files), `allocator-api2`, `hashbrown` 0.14 (the lock has 0.17.1, so a second copy), `rand` 0.8 and its family, `thiserror` 1.x (present), `ahash` and `anyhow` (present).
- Last release 2024-06-16; the project is not abandoned in the registry sense but has no release for 17 months, and its own Lua coverage is a question for the spike, not for this review. A dependency on an unreleased git revision to get fixes would not be allowed (part 3: only two git sources).

### `lunita` (S3)

- Pure Rust, `gc-arena` 0.7, `hashbrown` 0.17, `thiserror` 2, `ahash`, `anyhow`: the best fit with the current lock (`hashbrown` 0.17.1, `thiserror` 2.0.21 and `ahash` 0.8.12 are already there). New by name: `lunita`, `gc-arena`, `gc-arena-derive` (a proc macro, so `syn`/`quote`/`proc-macro2` are involved, which are very likely present already).
- Fuel and a memory limit exist by name. 24 `unsafe` tokens in 6 files in `lunita`, and 176 in 18 files in `gc-arena` 0.7.0 (the collector, which `piccolo` also uses at an older version).
- **Why it is a prototype only.** 454 downloads, three versions in two days, one repository owner, first published 2026-10-13. Check 6 flags it; an audit would have to cover the whole crate. The spike may measure it. Shipping it needs the maintainer picture to change or the code to be read in full.

### `luars` (S3)

- 249 `unsafe` tokens in 28 files. In non-test source: `std::fs` 48 hits, `std::process` 10, `std::env` 11, `std::net` 1, because its own standard library includes `io` and `os`. It has a `sandbox` feature, a memory limit and a hook. The spike must show what `sandbox` removes.
- Brings `chrono` (for `os.date`, with its own closure), `itoa`, `luars-derive` (proc macro), optional `serde`/`serde_json`. `chrono` is a large addition for a scripting host and is not in the lock today. Weakest fit for check 3 among the pure-Rust candidates.

### `omnilua` (S3)

- Eight crates from one author and repository (`omnilua`, `lua-vm`, `lua-gc`, `lua-parse`, `lua-code`, `lua-lex`, `lua-stdlib`, `lua-types`). No dependency from outside that set was found in the dependency lists of any of the eight (`serde` optional, derive optional). `lua-code` and `lua-lex` have no `unsafe`. 9 + 16 + 5 + 5 + 1 `unsafe` tokens: the smallest unsafe count of the group, concentrated in `lua-gc`.
- `default = ["full"]` enables `io`, `os`, `package`, `debug`, `coroutine`, `utf8`, `bit32`. A host takes `default-features = false` and adds only what scripts need; the standard-library crate's own default is `full` too, and `omnilua` sets `lua-stdlib` to no default features, which is the right shape but must be checked in the resolved graph.
- Memory limit and instruction limit by name. 53 versions in six months: fast-moving, so pins will go stale quickly and each update is a full diff review.

### Reading across the candidates

- The pure-Rust options add 3 to 12 packages and no foreign code. The C options add a dozen packages and 245 to 284 files of C or C++ that Bright cannot read itself. Neither shape is ruled out by the supply chain alone.
- No pure-Rust candidate has a track record close to `mlua`'s, and two of the four are under a year old. The checklist's item 6 applies to each; the decision record should weigh it against the foreign-code cost, and should say which audit work it is signing up for.
- Whichever is chosen, the audit work in checklist item 15 is the cost. A rough measure: `mlua` plus `mlua-sys` is about 1,100 `unsafe` tokens, `omnilua` is about 40, `piccolo` and its collector about 150.

## 3. The exact-revision pins for Lunatui and Graphite

### What exists to copy

The repository already depends on one git source by exact revision, the Prismattyc crates:

- `Cargo.toml` names the 40-character commit (`rev = "641103cb…"`), not a branch or a tag.
- `Cargo.lock` records the same commit in the source string, so `--locked` refuses a move.
- `deny.toml` has `unknown-git = "deny"` and `allow-git = ["https://github.com/moonbase2090/Prismattyc"]`.
- `docs/phase-1/dependency-audit.md` records, for the crates linked from that source, what unsafe code each has and what was and was not read, and says the pin is the control.
- `supply-chain/config.toml` marks the linked crates `audit-as-crates-io` so the vet tool treats them as third-party code.

Lunatui and Graphite follow the same pattern with these differences.

### How the two pins fit `deny.toml`

1. **Two entries, nothing wider.** Add exactly `https://github.com/moonbase2090/lunatui` and `https://github.com/moonbase2090/graphite` to `allow-git`, and nothing else: no `allow-org`, no registry change, `unknown-git` stays `deny`. Write each entry as the plain repository URL, with no `git+` prefix, no `?rev=` and no `.git`, exactly as the Prismattyc entry is written. `cargo deny check sources` matches it against the lockfile's git sources, which record the commit; the entry never names a commit.
2. **`deny.toml` cannot pin a revision.** It allows a repository. The revision is controlled by three things together: the exact `rev` in `Cargo.toml` (40 hexadecimal characters, no `branch`, no `tag`), the same commit in `Cargo.lock`, and `--locked` in every CI job. A review rule for the pin PR checks all three. A small script that fails when a git dependency in any manifest has no 40-character `rev`, or when the lock and the manifest disagree, would make this mechanical; it is a CI change, so it needs its own pull request with that explicit decision and is not part of this document.
3. **Graphite is a dependency of Lunatui, not only of Bright.** Lunatui's lockfile records its Graphite core crate as a git source at its own commit (`b11b9f7f…`). If Bright pins Lunatui and also Graphite directly, the two must name the same Graphite commit, or the lock holds two Graphite packages from two revisions. The pin PR picks a Lunatui commit whose Graphite commit is the one it pins for Bright, or takes Graphite only through Lunatui, and shows `cargo tree --locked -d` for duplicates. The Graphite repository has more crates than the terminal needs (`graphite-css`, `graphite-tui`, `graphite-dioxus`, `graphite-lunatui`, a `web` directory): the PR names the crates it takes and shows that the others are not in the lock.
4. **Both repositories are public, MIT-licensed first-party code.** Their manifests and `LICENSE` say MIT (the Graphite `deny.toml` comment says MPL-2.0 and is out of date; the PR must check the license fields of the crates it takes, not the comment).
5. **License allow list.** Lunatui's own `deny.toml` allows `OFL-1.1` (bundled fonts in its font and widget crates) and `BSD-2-Clause`, neither of which this repository allows. If the closure the PR takes includes those crates, each gets a per-crate `exceptions` entry (checklist 12), not a global addition. If the PR avoids the font crates, no entry is needed. This is a decision the PR states.
6. **An advisory ignore to look at.** Lunatui ignores an unmaintained-crate advisory for `ttf-parser` (the parser of the glyph rasterizer for its bundled fonts) with the reason that only compiled-in fonts are parsed. This repository's `deny.toml` has no ignore. If the closure includes it, the PR carries the same reasoned ignore with a date to look again, or avoids the closure.
7. **Size of the closure.** Lunatui's whole lockfile has 285 registry packages (196 at a version not in this lock); Graphite's has 93 (58 not in this lock). Those totals include their benchmark and test dependencies (`criterion`, `clap`, `proptest`, `ratatui` and others), which a dependent's lockfile does not carry. The real figure is what `cargo tree --locked` gives for the crates taken. The review of that list is the whole of checklist parts A to C, and the first pin PR is likely to be the largest lockfile change in the project. It should take the fewest crates and no more than one pin per PR.
8. **`all-features = true`.** `deny.toml` checks with every feature of the workspace members on. The pin PR must show that no feature of the pinned crates that this repository does not use pulls in extra packages; if one does, the manifest uses `default-features = false`.
9. **`cargo vet`.** Treat the pinned crates like the Prismattyc ones: `audit-as-crates-io` for each linked crate, so each is covered by an audit or a reasoned exemption, and a table in `dependency-audit.md` (or a new document of the same kind) that records what unsafe code each has and what was read. They are first-party, but the tool and the gate do not know that.

### How updates arrive

Only through a pin-bump pull request, one dependency per pull request:

1. The author changes the `rev` in `Cargo.toml` and runs `cargo update -p NAME --precise` for the git package, never a plain `cargo update`.
2. The description includes the dependency's comparison between the old and new commit, the list of its commits, and the diff of its lockfile (new, removed and changed packages). Every new package goes through the checklist.
3. The new commit is on the dependency's default branch and passed that repository's checks and its own review. A commit that is only on a branch is not pinned.
4. Where the Graphite commit moves, the Lunatui pin and the Graphite pin move in the same pull request, or the Lunatui commit is chosen so it already names the Graphite commit.
5. The decoder-identity steps (part 4) run in the same pull request.
6. Nobody enables automated updates for these two sources.

## 4. The decoder build identities and the lockfile

### What happens

The decoder identity and the image-path identity are each a SHA-256 over their listed source files, the manifest of `lumen-decoder` and the whole of `Cargo.lock` (`crates/lumen-decoder-tools/src/identity.rs`; the image path also hashes the manifest and build script of `lumen-term`). The release records in `release/decoder-ledger.json` (the two identities) and `release/gate-records.txt` (a line each for Linux and macOS) hold the identities of the last tree that was recorded. A change to `Cargo.lock`, to any listed source, or to the `lumen-term` manifest:

- makes the `release_gate` tests fail on every CI test job, with the message that the gate has to be redone for the new identity;
- makes `scripts/release-check.sh` refuse (its identity rule), so no release is cut;
- leaves a build without a matching record with images locked and alt text shown.

It does not depend on what changed in the lockfile. A script runtime in the terminal's closure, a Lunatui crate, or the bump of one unrelated crate changes both identities the same way, although none of them is in the decoder worker. The image-path identity is different: its terminal side is the terminal binary, so anything linked into `lumen-term` is part of what that identity describes.

### What was done before

Lockfile and source changes since the records were made (for example the screen-reader tree change and the preview version change) recomputed the two identities with `decoder-fuzz-tools identity <root> source-only decoder|image-path`, and replaced them in the ledger and in both record lines in the same pull request. That carries the earlier fuzz evidence forward. The records file says so: its basis is the guarded fuzz runs on earlier builds, and the frame parser and image host were not fuzzed. This is the working practice, and the test checks only that the committed identities match the tree. It does not check that the decoder's own dependencies stayed the same, which is what makes carrying the evidence forward honest.

### Plan for the Lua pull requests

1. **Spikes do not touch `main`.** A spike that adds a runtime runs on a throwaway branch or worktree with its own lockfile change and is never merged. No re-record is made for a spike.
2. **Few lock-changing pull requests, in this order.** The checklist is applied to each. Every one re-records.
   1. The Lunatui and Graphite pins (one pull request per pin, or one if the Graphite commit is shared).
   2. The chosen runtime and its helpers.
   3. Any later bump.
   A pull request that does not change the lockfile or a listed source needs no re-record, so a new crate that only has code in it (no new dependency) is separated from the pull requests above.
3. **Evidence that the decoder and the image path are unchanged is required before any record changes, and this document does not define it.** The tools tried so far are inventory, not proof, and equality of their output must not be read as a proof that a build is unchanged:
   - A package list, with or without features, misses a feature change on an existing crate.
   - A graph for the whole workspace unifies features across all members, so a feature that another member turns on hides a change to the worker.
   - `cargo tree` with the release build's `-p`, `--features` and `--target` is scoped to that build and is useful for reading what changed, but it is an approximation of the build: it does not show which dependency kind an edge has when a dependency moves from normal to build, and a record that is keyed by name and version cannot tell two git revisions of one package apart. The appendix script is for the reviewer's inventory and has these limits.
   What would be evidence is a record that keeps the complete source identifier of every package (including the git commit), the kind of every edge, the target distinctions and the features of each build unit, or a comparison of what the release build actually produces for the decoder worker and holder. Cargo's build unit graph (`cargo build --unit-graph`, which needs the unstable options flag) is the natural candidate and a rebuild comparison is the other. Choosing and implementing that check is the first piece of work in the implementation pull requests and has its own review. **Until it exists and has passed, the records in `release/` are not changed and no lockfile-changing pull request is merged.** Because the `release_gate` test fails on any lockfile change, that rule and the test agree: the first lockfile change waits for the proof method.
   For the review of a lockfile change in the meantime, the pull request carries the inventory the appendix produces for each shipped configuration (the exact `-p` set, flags and target triples of the release builds), so a reviewer can read what moved.
   **The image path cannot be shown unchanged by any of these when the new code is linked into the terminal.** Its identity describes the terminal binary, and the closure of `lumen-term` changes by construction if the script host or a Lunatui crate is a dependency of it. What a pull request can show is that every file the image-path identity lists is byte-identical except the lockfile and the manifest (`git diff origin/main -- <the listed files>`), and which dependency edges were added to the terminal. The records already say that the frame parser and the image host were not fuzzed, so a carry-forward for the image path is not evidence. It requires an explicit decision recorded in the pull request thread that accepts the image path as not fuzzed and now linking new code, and the pull request says so.
4. **Recompute and record, only once the evidence in item 3 exists and has passed.** Run `decoder-fuzz-tools identity <root> source-only decoder` and `... image-path`, replace the two values in `release/decoder-ledger.json` and in both lines of `release/gate-records.txt`, change nothing else in them, and add a sentence to the pull request saying the evidence is carried forward, what the item 3 evidence showed for the decoder, and, for the image path, what it could not show.
5. **Run and show:** `cargo test --locked -p lumen-decoder-tools --test release_gate` and `scripts/release-check.sh`. Both are in the Proof at the head.
6. **Recorded decision.** Each of these pull requests records, in its thread, an explicit decision to change the dependencies and, once item 3 allows it, to re-record. The re-record is part of the same decision; it is not a separate fuzz run and none is started.

### Open decision on the identity, with a recommendation

**Status (later change).** The identities now hash only the part of the lockfile that can change each build: the entries its crates reach, and each entry that uses one of them, with that entry's version, source and edges into the closure (`lock_view` in `identity.rs`, described in the release criteria). This is the lockfile form of the narrowing below, not the build-unit record: it still does not see a feature change made in the manifest of a crate that already uses the closure, which the whole-lockfile hash did not see either. Item 3 stands for anything that changes the closure or the terminal's.

The whole-lockfile hash makes every dependency in the project a decoder change. Two ways to stop that:

- **Narrow the identity to the decoder's own closure.** Hash a verified record of the decoder worker and holder builds (the item 3 evidence, with complete source identifiers, edge kinds, features and targets) in place of `Cargo.lock`. Lua and Lunatui changes then do not touch the decoder identity. The image-path identity needs its own definition, because the terminal binary is part of it. It is a change to the gate definition, to `identity.rs`, to the release criteria text and to the tests, and it changes both identities once. It makes the decoder half of item 3 unnecessary.
- **Keep the whole-lockfile hash and carry forward** each time, once the item 3 evidence exists.

Recommendation: carry forward with the item 3 evidence for the pins and the runtime, then propose the narrowing as its own pull request once the Lua work has settled, so the gate definition does not change in the middle of the first lock changes. If the architecture decision puts the script host in its own helper process, built as a separate binary crate that `lumen-term` does not depend on (as the decoder worker is), the closure of `lumen-term` stays unchanged and item 3 can then be shown for the image path as well; that is a reason to prefer it, and it is the architecture decision's to make. A separate workspace with its own lockfile for the script host is possible and is not recommended: it doubles the dependency review and CI, and the host would still be built and shipped with Bright.

Also keep in mind: the unsafe report and the vet configuration change in the same pull request as the lockfile, as in checklist items 15 and 16, and none of this adds a workflow job or a fuzz run.

## What this review does not claim

- That any candidate's VM is sound. The `unsafe` counts and the registry facts are reading aids. The audit of the chosen runtime is the work of checklist item 15.
- That the package lists are the resolved ones. They are by name from dependency metadata and the Lunatui and Graphite lockfiles; the pull request replaces them with `cargo tree`.
- That a candidate's sandbox switches work. Those names exist in the source; each spike has to show that scripts cannot reach files, processes or the network, and that limits fire.
- That the fuzz evidence applies to a build with a changed closure. Part 4 says when it may be carried forward and when it may not.
- Anything about the Lunatui and Graphite code beyond their manifests, lockfiles and deny files.

## Appendix: commands a reviewer can run

Both scripts use only the Python standard library. Save each to a file outside any downloaded or extracted data, and run it with the interpreter's isolated mode (`-I`) so nothing from the current directory is imported. Extract a `.crate` only into a new, empty directory; `check_crate.py` reads the archive in memory and extracts nothing.

### One crate: registry, download and lockfile checksums, and what to read

Compare three values: the checksum in `Cargo.lock`, the registry's checksum for that version, and the SHA-256 of the downloaded `.crate`. The script also prints the build files, the C and C++ file count and the counts of `unsafe`, `extern "C"`, `std::fs`, `std::net`, `std::process` and `std::env` in the non-test source.

```
python3 -I check_crate.py NAME@VERSION Cargo.lock
```

```python
"""usage: python3 -I check_crate.py NAME@VERSION [LOCKFILE]
Compares the registry checksum, the SHA-256 of the downloaded .crate and (when a
lockfile is given) the lockfile checksum, then counts what a reviewer reads."""
import hashlib, io, json, re, sys, tarfile, urllib.request

def get(url):
    req = urllib.request.Request(url, headers={"User-Agent": "supply-chain-review"})
    return urllib.request.urlopen(req, timeout=60).read()

name, version = sys.argv[1].split("@")
registry = json.loads(get(f"https://crates.io/api/v1/crates/{name}/{version}"))["version"]
data = get(f"https://static.crates.io/crates/{name}/{name}-{version}.crate")
actual = hashlib.sha256(data).hexdigest()
locked = None
if len(sys.argv) > 2:
    for block in open(sys.argv[2]).read().split("[[package]]")[1:]:
        if f'name = "{name}"' in block and f'version = "{version}"' in block:
            m = re.search(r'checksum = "([0-9a-f]+)"', block)
            locked = m.group(1) if m else None
print("registry", registry["checksum"], "yanked" if registry["yanked"] else "not yanked")
print("download", actual, "MATCH" if actual == registry["checksum"] else "MISMATCH")
if locked is not None:
    print("lockfile", locked, "MATCH" if locked == actual else "MISMATCH")
archive = tarfile.open(fileobj=io.BytesIO(data), mode="r:gz")
files = [m for m in archive.getmembers() if m.isfile()]
text = {m.name: archive.extractfile(m).read().decode("utf8", "replace")
        for m in files if m.name.endswith(".rs") and not re.search(r"/(tests|benches|examples)/", m.name)}
count = lambda pattern: sum(len(re.findall(pattern, t)) for t in text.values())
print("build files", [m.name for m in files if re.search(r"(^|/)build(\.rs|/)", m.name)])
print("C/C++ files", sum(1 for m in files if re.search(r"\.(c|cc|cpp|h|hpp)$", m.name)))
for label, pattern in [("unsafe", r"\bunsafe\b"), ("extern C", r'extern\s+"C"'), ("std::fs", r"std::fs"),
                       ("std::net", r"std::net"), ("std::process", r"std::process|Command::new"), ("std::env", r"std::env")]:
    print(label, count(pattern))
```

### One release build: the scoped inventory (not a proof)

Run these in the repository root on `origin/main` and on the head, with the flags of the release build being checked (`FLAGS`, for the terminal `--features window`) and its target (`TRIPLE`), then `diff` the two outputs to read what moved. Equal output does not show that a build is unchanged (part 4, item 3): the script keys the lockfile by name and version, shows the same tree when a dependency moves between normal and build, and cannot tell apart two git revisions of one package unless the tree line names them.

```
set -euo pipefail
cargo tree --locked -p lumen-decoder -p lumen-holder --target TRIPLE -e normal,build \
  --prefix depth --format '{p}|{f}' > decoder.raw
python3 -I closure.py "$PWD" Cargo.lock < decoder.raw > decoder-TRIPLE.txt
cargo tree --locked -p lumen-term FLAGS --target TRIPLE -e normal,build \
  --prefix depth --format '{p}|{f}' > terminal.raw
python3 -I closure.py "$PWD" Cargo.lock < terminal.raw > terminal-TRIPLE.txt
```

`cargo tree` resolves the selected packages and flags the way the matching `cargo build` does, from the lockfile, and `--locked` makes it fail rather than change the lockfile.

```python
"""usage: python3 -I closure.py WORKSPACE_ROOT LOCKFILE < cargo-tree-output

Reads `cargo tree --prefix depth --format '{p}|{f}'` output and prints it again with
the lockfile checksum of every registry package added and checkout paths removed.
The depth numbers and the order are kept, so the dependency edges stay in the record.
Any line it cannot read, and any package missing from the lockfile, is an error."""
import re, sys

root, lockfile = sys.argv[1].rstrip("/"), sys.argv[2]
lock = {}
for block in open(lockfile).read().split("[[package]]")[1:]:
    name = re.search(r'name = "([^"]+)"', block).group(1)
    version = re.search(r'version = "([^"]+)"', block).group(1)
    source = re.search(r'source = "([^"]+)"', block)
    checksum = re.search(r'checksum = "([^"]+)"', block)
    lock.setdefault((name, version), []).append((source.group(1) if source else "", checksum.group(1) if checksum else "-"))

line_re = re.compile(r"^(\d+)(\S+) v(\S+?)(?: \(([^)]*)\))?( \(\*\))?\|(.*)$")
out = []
for raw in sys.stdin.read().splitlines():
    if not raw.strip():
        continue
    m = line_re.match(raw)
    if not m:
        sys.exit("cannot read: " + raw)
    depth, name, version, where, again, feats = m.groups()
    if where == "proc-macro":
        where = None
    if where and where.startswith(root + "/"):
        source, checksum = "path:" + where[len(root) + 1:], "-"
    elif where and where.startswith("/"):
        sys.exit("path outside the workspace: " + raw)
    else:
        found = lock.get((name, version), [])
        if where:
            found = [e for e in found if where in e[0]]
        if len(found) != 1:
            sys.exit("%d lockfile entries for %s %s %s" % (len(found), name, version, where or ""))
        source, checksum = found[0]
    out.append(" | ".join([depth, name, version, source, checksum, feats, "(repeat)" if again else ""]))
if not out:
    sys.exit("empty tree")
print("\n".join(out))
```

### Registry checksums of the versions reviewed (SHA-256, all matched the downloaded `.crate`):

| Package | Version | Checksum |
|---|---|---|
| `mlua` | 0.12.3 | `b9d9ed6deb2d17dbd89b71140f7fb8c6a3e5d897cd1bbc82ffaec1658bed6983` |
| `mlua-sys` | 0.14.0 | `8db86de232224cf3909104dd1a2b46eaf94f0f31e137dd15f1ff185a1e54a31f` |
| `luau0-src` | 0.24.1+luau748 | `ab2f621c6f730cd6bce953ba86144e1c3acd1e7b4f0032bfac14d31ea2c9fb34` |
| `lua-src` | 551.1.1 | `fc850974ab58b3b4bb65ac2415a077861a1c16b087629ee01cd04ccb9c82be61` |
| `piccolo` | 0.3.3 | `003bf52de285e1ff1adcbc6572588db3849988ea660a2d55af3a2ffbc81f597f` |
| `gc-arena` | 0.7.0 | `160a11f93020eea95cb4c59e2eda2e4c6353f75aa4fbb01f2bf8729b2e4d6dd2` |
| `lunita` | 0.1.2 | `de7e3ba4715506a8748f42039ab7679da7f6f23e3d3e334e008f1a8afed10478` |
| `luars` | 0.26.3 | `5c6c2c8be67fc47e6ab546c46b20c2e3576629e0abec27483af20ea048677239` |
| `omnilua` | 0.7.6 | `0c49a71dd61bb4315c5d91098ee7bb3589dd36fbce1849f31e4f3d04e0ac30d7` |
| `lua-vm` | 0.7.6 | `9e89b5f96de681c0d29c058df50f94a6358c0f3c77b3daae8cfebb02fe369e5e` |
| `lua-gc` | 0.7.6 | `dfadc26dd4bcfb6593c6d52b97af80699c5061179b436cc8a74100a9642eb0fd` |
| `lua-stdlib` | 0.7.6 | `cd273427d7a5b8a38fc05de74c63fed5a8892085e6a7a8cc8881139fd9204402` |
| `lua-types` | 0.7.6 | `858339c83c3717c06eb43567ae16028e14f319ae9ee64e275280eddd7d8f72da` |
| `lua-parse` | 0.7.6 | `b486c85b41fa1bd0d8fca48c0594d8e1a08705cea56667b6b3334edc154aad60` |
| `lua-code` | 0.7.6 | `ef3b224a075c57481cfb0f33dc82a8449c989289893d0bafd48ebde01c65f6ae` |
| `lua-lex` | 0.7.6 | `ad9dc4091ef3a438d27c36cf315c1e4a7efdeff14f80f1021a284fedd8df642d` |

`gc-arena` 0.5.3 (the version `piccolo` needs) was downloaded and its checksum matched the registry's; it is not repeated here because that version is not the one a new pin would take.
