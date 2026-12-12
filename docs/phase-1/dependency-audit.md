# Phase 1 dependency audit gate

What the gate checks, what it does not, and where the unsafe and FFI boundary sits. The gate has two machine checks that run on every pull request (`supply-chain` in `.github/workflows/rust.yml`) and one document, this one, that records the manual part. The `supply-chain` check is advisory until a maintainer lists it as a required status in the repository settings and the policy: a failing run does not block a merge today.

## The two checks

1. **`cargo vet --locked`.** Every third-party crate in the lockfile is covered by an audit in `supply-chain/audits.toml` or by an **exemption** in `supply-chain/config.toml`. A new or updated dependency fails the check until someone adds one of the two.
   - **What the numbers mean.** At the first run all 252 third-party packages are exempted and none is audited. **An exemption is not an audit**: it records that the crate was already in the tree when the gate started and has not been reviewed by us. The exemption list is the backlog, not evidence. Importing other projects' public audit lists would cover about 40 of them, but those files carry reviewers' email addresses, which the repository's text rules do not allow; that is a later decision.
   - **The version policy.** `lumen-term` and `portable-pty` carry `audit-as-crates-io` so that the tool treats them as third-party code to be covered. The other Prismattyc crates the build links are not in the tool's set, so they are covered by the manual review below and by the pin check, not by this tool.
2. **`scripts/unsafe-report.py check`.** For each root crate on the four paths below, the unsafe-code counter runs over the whole dependency tree for the Linux target and the per-package totals (every unsafe item in the source files, not the counter's host-dependent used/unused split) is compared with `docs/phase-1/unsafe-report.json`. Any difference fails: a new dependency with unsafe code, a bumped version, a crate that stops forbidding unsafe, a change in count. After looking at each line, `scripts/unsafe-report.py write` regenerates the file. The counts are the tool's, not a review: they say how much unsafe code there is, and say nothing about whether it is sound.

## The paths

| Path | Root crates | What is on it |
|---|---|---|
| Frame | `lumen-detector` | The split-safe frame detector that runs ahead of the VT parser. No dependencies (the VT parser crate is a dev-dependency used by its tests). `#![forbid(unsafe_code)]`; the report shows 0 unsafe items. |
| Key | `lumen-seal`, `lumen-sealed` | The seal decision and the sealed channel (authenticated frames). `lumen-sealed` forbids unsafe code and the report shows 0 unsafe items in it; its dependencies are the RustCrypto and `getrandom` family, 24 packages, 14 with unsafe code (the usual SIMD, `zeroize`, `cpufeatures` and `getrandom` code). `lumen-seal` denies unsafe code and allows it in one module. |
| Parser | `lumen-decoder`, `lumen-term` | The image decoder worker (`png`, `image-webp`, `zune-jpeg`, and their `unsafe`-using helpers) and the terminal that links the upstream VT core. 125 packages for `lumen-term`, 78 with unsafe code, most of them operating-system and graphics bindings. |
| Script host | `bright-script-worker` | The script worker: one Luau script per process, through `mlua`, `mlua-sys` and the vendored Luau VM (`luau0-src`). It is a separate binary; no other workspace crate depends on it, so its closure is counted on its own. 16 packages, 12 of them with unsafe code, most of it in `mlua` and `mlua-sys` (the binding) and `memchr`, `libc` and `parking_lot_core`. |

## Our own unsafe and FFI boundary

Unsafe code is confined to named modules; each crate that has any denies it at the crate root and allows it in those modules with a written reason.

| Crate | Where unsafe is allowed | What it wraps |
|---|---|---|
| `lumen-decoder` | `ffi_alloc.rs`, `ffi_process.rs`, `ffi_sandbox.rs` | The capped allocator, process control (resource limits, signals, descriptors), and the sandbox (seccomp on Linux, the sandbox profile on macOS). The decoding module has no unsafe code and there is no C library in the worker. |
| `lumen-seal` | `ffi_linux.rs` | The namespace-parent ioctl and the pid file descriptor reads of the seal decision. Linux only. |
| `lumen-holder` | `ffi_linux.rs`, `spawn.rs` | The system calls the holder and its spawner need (one wrapper per call, each `unsafe` block says why it is sound), and the spawner. |
| `lumen-gates` | `ffi_cred.rs`, `ffi_mem.rs` | Socket-credential primitives for gate G1 and memory-locking primitives for gate G6. |
| `lumen-term` | `ffi_context_menu.rs` | The one call that shows the right-click menu in the window, which the menu library marks `unsafe` because it takes a raw window pointer. The pointer comes from the window's own handle on the thread that owns the window. macOS and Windows only; the module is not built on Linux. |
| `lumen-term` | `ffi_executable.rs` | On macOS, `proc_pidpath` supplies the kernel path of the running process. A linked launch checks that path before restarting Bright from its real directory. The call receives the process's own ID and a writable buffer with its length. |

Every other workspace crate forbids unsafe code, through `#![forbid(unsafe_code)]` or the workspace lint `unsafe_code = "forbid"`. The five crates above set their own `deny` in their manifests, so adding unsafe code to any crate is a visible change to a manifest or a crate root.

## The reused VT core

The workspace pins the VT core to `bd7d637615516590853f66b60fff86702b2deabb` for the emulator’s scrollback byte limit. The normal dependency tree of `lumen-term` contains `prismattyc-core`, `prismattyc-emulator`, `prismattyc-protocol`, the vendored `portable-pty`, and the newly linked `prismattyc-process`. The separate `lumen` crate also declares `prismattyc-render` at the same pin.

| Path checked from `641103cb41fb` to `bd7d63761551` | Descriptor ownership and reachability |
|---|---|
| Starting a terminal child on Unix | `lumen-term/src/pty.rs` uses the emulator’s spawn methods. The vendored PTY now calls `prismattyc_process::spawn`. On macOS that call holds the process crate’s launch mutex across spawn. On Linux it launches the configured command directly. The existing child-side hook still maps the requested descriptors before closing the others. The Linux sealed shell and the optional Unix multiplexer client use that mapping for their respective channel and key descriptor. |
| Process crate descriptor helpers | `fd::socket_pair` and `fd::receive` return owned descriptors. Linux requests close-on-exec during acquisition. On macOS the helpers set close-on-exec under the same mutex used for launch. We traced the terminal through the PTY’s spawn call. It does not call these two helpers. |
| Reading, ending and handing off a PTY | The terminal takes the ordinary reader and input writer at startup, polls the child and calls `kill_and_reap` on drop. The updated emulator distinguishes an owned child from a handed-off or already reaped child. Its separate handoff API can duplicate a master with close-on-exec or adopt an owned master. The vendored adoption code reads the slave name and sets close-on-exec, with the descriptor owned on error paths. The terminal does not call that handoff API. |

The Linux-target inventory records 244 unsafe expressions for `portable-pty` (previously 233), 32 for the emulator (previously 11), and 104 for the process crate. These totals cover source in each package, including code outside the terminal paths traced above. The exemption covers the exact vendored PTY revision. The historical review below records the scope of the earlier inspection.

Reviewed at `ca7b9f8d6541`:

| Crate | Unsafe in what the terminal builds | Review |
|---|---|---|
| `prismattyc-core` | None. The 12 items the counter reports are in `examples/scroll_allocations.rs`, an example that is not linked. | Searched the crate for `unsafe`: only that example. |
| `prismattyc-protocol` | None. | Searched the crate for `unsafe`: no matches. |
| `prismattyc-render` | None. | Searched the crate for `unsafe`: no matches. |
| `prismattyc-emulator` | 2 production sites. `graphics/file_transport.rs`: `libc::geteuid()` for the owner check of a file offered by an image upload (no pointers). `lib.rs`: `libc::fcntl(fd, F_GETFD)` on a descriptor the code owns, to refuse a child descriptor that is not close-on-exec; the code carries a `SAFETY` comment. The other 25 sites in the file are in `#[cfg(test)]` code (test pipes, `std::env::remove_var`). | Both production sites read. |
| `portable-pty` (vendored) | About 50 sites in 6 files, mostly the PTY plumbing: `openpty` and `from_raw_fd` for the master and slave, `ttyname_r`, `tcgetattr`, the window-size ioctl, `tcgetpgrp`, `fcntl` for close-on-exec, `kill(SIGHUP)`, `strsignal`, and `getpwuid` for the default shell and home directory. The Windows files (`win/`) are not built on the supported platforms. | Classified by the system call each site makes. **Not read line by line**; this is the open item below. |

The VT core's unsafe code is a review obligation in this repository: the tool does not cover those crates, so nothing waives it. The pin is the control: `Cargo.toml` pins the revision, `deny.toml` allows only that repository as a git source, and a change of the revision changes the report (the package versions and counts), which fails the check until this table is looked at again.

## The Lunatui core crate

One crate from the Lunatui repository is pinned: `lunatui-core` 0.1.48 at `e2fadaf9990673ce0ca51915003178d2a37e49e1`, a commit on that repository's default branch. Only `bright-elements`, a new crate that is not published, declares the dependency. No existing crate depends on `bright-elements`, so the terminal, the decoder, the holder and the sealed layers do not link it (the dependency trees of `lumen-term` and `lumen-decoder` are unchanged; see the pull request that added the pin).

| Item | What was found |
|---|---|
| Source | `Cargo.toml` names the 40-character commit; `Cargo.lock` records the same commit; `deny.toml` allows the repository as a git source and `cargo vet` carries an exemption for exactly that version and commit. |
| License | `MIT AND Unicode-3.0` in the manifest; the repository's `LICENSE` is MIT. Both are on the allow list. |
| Registry dependencies | `unicode-segmentation` 1.13.3, which the lock already carries at that version. `libm` is optional (the `render-color` feature) and is not enabled, so it is not in the lock. No registry package is added. |
| Build script, proc macro | None. |
| `std::fs`, `std::net`, `std::process`, `std::env`, `extern "C"` | None in the crate's source. |
| Unsafe code | 24 `unsafe` tokens in four files, all under `src/simd/`: the printable-width and first-mismatch kernels for SSE2, AVX2 and NEON (`ascii_width.rs` 9, `first_mismatch.rs` 10, `detect.rs` 2, `mod.rs` 3), a `cpuid` and `xgetbv` read, and one `unsafe impl Sync` for a table of function pointers that is published once behind an atomic flag. |
| What was read | `mod.rs` (the publication of the kernel table), `ascii_width.rs` (all three kernels) and the call sites in `first_mismatch.rs` and `detect.rs`. Each unsafe block carries a `SAFETY` comment; the loads stay inside the slice by a length check before each one. The `first_mismatch.rs` kernels, the `cpuid` assembly in `detect.rs` and `row_diff.rs` (no `unsafe`) were not read line by line. The rest of the crate (about 25 files) has no `unsafe` and was searched, not read. |

The `lunatui-core` source was read at the pinned commit. Nothing in the repository calls into it yet, so none of this code runs in a Bright binary.

## The Graphite core crate

One crate from the Graphite repository is pinned: `graphite-core` 0.1.8 at `546e63aa26dd3bf52bac07628dc9629c20140f93`, a commit on that repository's default branch (the release commit of 0.1.8). It is the root package of that repository, taken with its default features only. Like `lunatui-core`, it is declared only by `bright-elements`, so the terminal, the decoder, the holder and the sealed layers do not link it.

| Item | What was found |
|---|---|
| Source | `Cargo.toml` names the 40-character commit; `Cargo.lock` records the same commit; `deny.toml` allows the repository as a git source; `cargo vet` carries an exemption for exactly that version and commit. |
| License | `MIT` in the manifest and the repository `LICENSE`. On the allow list. |
| Registry dependencies | `unicode-segmentation` (requirement `1.13.3`), which the lock already carries at 1.13.3. The optional `toml` (the `serde` feature) is not enabled, so it is not in the lock. No registry package is added. |
| Build script, proc macro | None. |
| `std::fs`, `std::net`, `std::process`, `std::env`, `extern "C"` | None in the crate's source (24 files). |
| Unsafe code | None: the word `unsafe` does not appear in the source. The crate does not carry `#![forbid(unsafe_code)]`, so a later revision could add it; a bump of the pin is a change to this table. |
| What was read | The file list and the crate root, and the search above. The 24 source files (about 5,900 lines of design-token types, colour maths and layout helpers) were not read line by line. |

Nothing in the repository calls into it yet.

## The script runtime

The script worker, `crates/bright-script-worker`, is the only crate that declares `mlua` (0.12.3, `default-features = false`, feature `luau`). Nothing in the workspace depends on the worker: the terminal starts it as a separate process. The terminal, the decoder, the holder and the sealed layer do not have it in their dependency trees.

| Item | What was found |
|---|---|
| Packages added | `mlua` 0.12.3, `mlua-sys` 0.14.0, `luau0-src` 0.24.1+luau748, `bstr` 1.14.0, `either` 1.19.0, `maybe-dangling` 0.1.2, `rustc-hash` 2.1.4, all from crates.io. `rustc-hash` 1.1.0 stays for the graphics crates, so it has two versions. Its other dependencies were already in the lock at versions it accepts: `libc`, `memchr`, `num-traits`, `parking_lot` (with `lock_api`, `parking_lot_core`, `scopeguard`) and `smallvec`, and at build time `cc`, `cfg-if` and `pkg-config`. |
| Source | crates.io only; each `.crate` file's SHA-256 matches the lock checksum and the registry's. |
| License | `mlua`, `mlua-sys`, `luau0-src`: MIT; vendored Luau: MIT. The four helpers are MIT or Apache-2.0 (or Zlib). All on the allow list; `cargo deny` passes without an exception. |
| Build script | `mlua-sys` runs `luau0_src::Build`, which compiles the vendored C++ with the `cc` crate. It reads its own environment variables (`OUT_DIR`, `TARGET`, `HOST`, `LUAU_CXXFLAGS`, `LUAU_INCLUDE_DIRS`, `CXXSTDLIB`), clears its own build directory and runs nothing but the compiler. No network access, no download. Every build of the workspace now needs a C++ compiler. |
| Vendored source | Every file under `luau/` in `luau0-src` matches the upstream Luau 0.748 release byte for byte, except `luau/Custom/src` (43 lines: a metatable pointer getter, a GC dump and a flag setter, none reachable from a script). |
| `std::fs`, `std::net`, `std::process`, `std::env` | In `mlua`: a file read for host-side chunk loading, an error conversion, and `abort` on a panic in drop paths. None is reachable from a script. The worker loads no standard library that reaches the system and removes the globals that load code. |
| Unsafe code | `mlua`, 576 `unsafe` tokens; `mlua-sys` (Luau part), 148; the worker itself forbids unsafe code. The per-package counts are in the unsafe report under `bright-script-worker`. |
| What was read | The two build scripts in full, the allocator and memory limit, the callback and panic boundary, and the interrupt path (the `cargo vet` audits in `supply-chain/audits.toml` say what each covers). The 126,082 lines of the Luau VM were not read line by line: they are upstream Luau, checked byte for byte against the release, and they run only in the worker process. |

## What this does not claim

- That the exempted dependencies are audited (`cargo vet` reports 277 exemptions at the time of writing; the number moves with the lock). They are not.
- That any unsafe code in the report is sound. The report counts.
- That the `portable-pty` sites are reviewed beyond their call names, or that the `zune-jpeg`, `png`, `image-webp` and RustCrypto code has been reviewed by us: the decoder's protection against bugs in them is the process sandbox and the fuzz campaign (`decoder-fuzz-campaign.md`), not an audit.

## Open items

- Read the `portable-pty` unsafe sites line by line and record the result in the table above.
- Turn the exemptions for the crates on the three paths into audits, starting with the decoder's libraries and the sealed channel's cryptographic crates, and shrink the exemption list as that is done.
