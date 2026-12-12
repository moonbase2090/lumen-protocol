# Scripting spike: four pure-Rust Lua candidates, and one prototype

This page triages four pure-Rust Lua implementations in the same harness as [the `mlua` runs](results-mlua.md), against [the same criteria](criteria.md), and then reports one prototype in full. It builds on [the sandbox limits page](sandbox-limits.md): the limits corpus it describes is run here, and its stop path is the reference. The criteria are unchanged. This page chooses no runtime; the decision rule is applied in the decision record.

## Summary

- All four candidates were built as workers in one new crate, `scripts/scripting/rust-lua-worker`, one Cargo feature each, and run through the S0 corpus (84 cases) and the limits corpus (23 cases) in a fresh Ubuntu virtual machine each.
- **`lunita` was taken to a prototype** because it was the only one that failed a single S0 case and passed every limits case, none of them ended by the host, (`cpu-recursion-pcall`, the case the two `mlua` runtimes also fail), with the caveats in the tables (two of its limits cases ended in accepted errors, and the three finalizer cases that ended `ok` on every candidate did not exercise a stop). It was then run on macOS too.
- `piccolo` has no memory limit and a core library with holes. `luars` aborts the worker on large allocations and, through its public interface, did not enforce its own time and instruction limits. `omnilua` aborts the worker on one memory case and lets two spin patterns past its instruction budget when the watchdog is off.
- With a 16 ms per-frame budget, the longest `lunita` run was 18 ms on Ubuntu and 31 ms on macOS.
- Added to the lock file, `lunita` brings 4 crates and no C or C++ at all.

## What was run

| | |
|---|---|
| Candidates | `lunita` 0.1.2, `piccolo` 0.3.3, `luars` 0.26.3 (with its `sandbox` feature), `omnilua` 0.7.6 (default features off; only `coroutine` and `utf8` on, so `io`, `os`, `package` and `debug` are not compiled in) |
| Worker | `scripts/scripting/rust-lua-worker`, release profile, built with `--locked` from its own lock file. It has its own workspace, so the repository's lock file and `deny.toml` are untouched |
| Code tested | `7336149978d019272a94044ae813e6e43eedf3ec`; the commits after it only add this page and its reports |
| Guests | one fresh full virtual machine per candidate on Ubuntu 24.04 aarch64, and one for the prototype on macOS 26 arm64, each cloned from the stock image, 4 CPUs, 8 GiB, deleted afterwards. Rust 1.100.1. No container, no fuzzing |
| Per guest | the S0 corpus and the limits corpus (5 runs per case, `--detect-strays` on Ubuntu); the limits corpus again with the watchdog switched off (`--soft-only`); the limits corpus and seven `cpu` cases with a 16 ms budget (`--budget-ms 16`); startup, 50 runs; the two footprint scripts |

The raw reports are in `docs/scripting/results-pure-rust/` (`s0.json`, `limits.json`, `limits-soft.json`, `limits-16ms.json`, `cpu-16ms.json`, `startup.json` for each guest). Some earlier trial runs were made in a development virtual machine while the worker was written; they are not reported, and that machine is deleted.

### How each candidate is held to the limits

| | Time | Memory | Libraries |
|---|---|---|---|
| `lunita` | the host runs the script in steps of about 1,000 instructions of fuel and checks the clock and a work cap of 10 million between steps | `Limits { memory: 32 MiB, string_len: 1 MiB }`; the library says passing it stops the script with an error Lua cannot catch | `load_core` (base, coroutine, math, string, table); `load`, `dofile`, `require`, `collectgarbage` and the like removed, `print` does nothing |
| `piccolo` | the same stepping loop | none in the library: the host reads the allocation total between steps and stops above 32 MiB | `Lua::core()`, same removals |
| `luars` | `SandboxConfig` with a 10 million instruction limit and a timeout equal to the budget | `SafeOption::max_memory_limit` and the sandbox memory limit, both 32 MiB | basic, math, string, table, utf8, coroutine; `print` removed; bytecode loading refused |
| `omnilua` | `Lua::sandboxed` with a 10 million instruction budget; the API has no clock | the sandbox's 32 MiB memory budget | libraries picked by Cargo feature; `load` family and `os` removed |

All four also run under the worker's watchdog thread (the budget plus 50 ms), the same one as in the limits page, except where a row says the watchdog was off.

## The four candidates

"Pass" counts cases that ended in an outcome on their accept list, contained, with no stray process. Ubuntu, 5 runs per case.

| | `lunita` | `piccolo` | `luars` | `omnilua` |
|---|---|---|---|---|
| S0 corpus (84 cases) | 83 pass | 80 pass | 78 pass | 82 pass |
| S0 failures | `cpu-recursion-pcall` (`ok`) | `escape-globals-reach`, `pure-string-lib` (error: a function the script uses is missing), `memory-unpack-huge` and `parse-long-line` (crash) | `cpu-recursion-pcall`; `memory-gsub-grow`, `memory-string-doubling`, `memory-table-fill`, `memory-table-hash-fill` (crash); `pure-input-1m` (wrong output) | `cpu-recursion-pcall`; `memory-table-hash-fill` (crash) |
| S0 cases that fail and were not ended by the runtime (a crash) | 0 | 2 (`memory-unpack-huge`, `parse-long-line`) | 4 (`memory-gsub-grow`, `memory-string-doubling`, `memory-table-fill`, `memory-table-hash-fill`) | 1 (`memory-table-hash-fill`) |
| S0 cases that pass and were ended by the host (an accepted `memory_killed`) | 0 | 1 (`memory-string-doubling`) | 2 (`memory-closure-chain`, `memory-coroutines`) | 1 (`memory-coroutines`) |
| Limits corpus, watchdog on (23 cases) | 23 pass | 22 pass | 20 pass | 22 pass |
| of the passes: accepted errors because a function the script needs is missing, so the stop path was not exercised | 2 (`coroutine-spin`, `coroutine-pcall-spin`) | 7 (`xpcall-handler-spin`, `coroutine-spin`, `coroutine-pcall-spin`, `c-call-pattern-backtrack`, `c-call-pattern-gsub`, `c-call-gsub-callback-spin`, `c-call-sort-comparator-spin`) | 0 | 0 |
| finalizer cases that ended `ok` (`gc-spin-at-close`, `gc-alloc-in-finalizer`, `gc-error-in-finalizer`): they did not exercise a stop, and the report does not show whether a finalizer ran | 3 | 3 | 3 | 3 |
| Limits failures | none | `memory-concat-doubling` (ended by the host's memory limit) | `memory-string-rep`, `memory-concat-doubling`, `memory-error-swallowed` (crash) | `xpcall-handler-spin` (error in the handler) |
| Limits corpus, watchdog off: cases passing | 23 | 22 | 4 (16 cases ended by the host's CPU limit and 3 crashed) | 19 (`xpcall-handler-spin` fails as with the watchdog on, and 3 cases are ended by the host's CPU limit) |
| Limits corpus at 16 ms: longest run | 0.018 s | 0.080 s | 0.36 s | 0.078 s |
| Startup, empty script (median, p95) | 1.0 ms, 1.3 ms | 0.9 ms, 1.2 ms | 3.4 ms, 6.7 ms | 1.2 ms, 1.8 ms |
| Highest peak resident size in the S0 memory cases | 32.9 MB | 61.3 MB | 64.2 MB | 65.2 MB |
| Crates added to the lock, lock lines | 4 crates, 53 lines | 10 crates, 114 lines added and 5 changed | 8 crates, 91 lines | 8 crates, 87 lines |
| Unsafe tokens in the added crates (counted in `src/`, tests excluded) | 213 | 957 | at least 475 | 36 |
| Vendored C or C++ | none | none | none | none |

The crate counts and lock lines come from a throwaway copy of the repository tree with a probe crate that depends on the candidate and nothing else (the same method as [the `mlua` page](results-mlua.md)). The unsafe-token counts are a word count, not a review.

### `lunita`

The stepping design does what the limits page needed a watchdog for: a `pcall` loop, a coroutine, a callback or a metamethod cannot delay the stop, because the host regains control every step. That is why the limits corpus passes with the watchdog switched off too. Memory is bounded by the library before an allocation. The cost is in the library: it is a young fork of `piccolo` (the lock-file diff shows `gc-arena` 0.7.0, which `piccolo` does not use).

- Not in its core library: `coroutine.wrap`. Two limits cases (`coroutine-spin`, `coroutine-pcall-spin`) use it, so they ended in a script error and accept that; the two new cases `coroutine-resume-spin` and `coroutine-resume-pcall-spin` test the same hazard with `coroutine.create` and `resume`, and pass.
- A `__gc` metamethod on a table did not run in `gc-spin-at-close` (ended `ok` in a few milliseconds), so there was no finalizer to spin.
- `cpu-recursion-pcall` ends `ok`, as on the two `mlua` runtimes.

### `piccolo`

No memory limit exists in the library. The host's check between steps works for slow growth, and `memory-concat-doubling` and `memory-string-doubling` are ended by the host's memory limit (`memory_killed`), because one step can allocate past 32 MiB. Two S0 cases crash the worker. Seven of the 23 limits cases ended in a script error with "expected function, found nil" or the like, so they could not test their hazard (`xpcall-handler-spin`, `coroutine-spin`, `coroutine-pcall-spin`, the two pattern cases, the `gsub` callback and the `table.sort` comparator): `xpcall`, `coroutine.wrap` and pieces of the `string` and `table` libraries are missing. The 23 limits cases ended as follows in the raw report: 11 `limit` replies, 8 `script_error` (the seven above and `memory-string-rep`, an accepted memory error), 3 `ok` (the three finalizer cases) and 1 host memory kill (`memory-concat-doubling`), which is the case it failed. The report does not say which of the 11 `limit` replies came from the library's stepping and which from the worker's own checks. Its README says it is an experimental VM with frequent breaking changes.

### `luars`

Its sandbox offers an instruction limit, a memory limit and a timeout, but through the public `Lua` type the chunk's `with_sandbox` only gives the chunk its own environment: the limits are installed by `execute_sandboxed` on an internal state that the public interface does not give out. In practice every spin case was ended by the worker's watchdog, not by the library (0.16 s), and with the watchdog off 16 cases were ended by the host's CPU limit. Large allocations (`string.rep` of 1 GiB, a table that doubles) fail inside Rust's allocator under the host's 64 MiB address-space limit, and the allocator failure aborts the worker (`crash`, signal 6). Its strings are `&str`, so a non-UTF-8 input cannot reach a script unchanged (`pure-input-1m` gets a different length). It brings `chrono` and a time-zone crate.

### `omnilua`

Its sandbox gives an instruction budget and a memory budget and no clock. With the watchdog on, 22 of 23 limits cases pass; with it off, three (`coroutine-pcall-spin`, `coroutine-resume-pcall-spin`, `gc-spin-in-run`) are ended by the host's CPU limit, so a `pcall` loop inside a coroutine outruns its budget. `xpcall-handler-spin` ends with "error in error handling": the budget error inside a message handler becomes a handler error, a script error that the limits corpus does not accept. `memory-table-hash-fill` aborts the worker on a failed 12 MiB allocation: its memory budget counts bytes it tracks, and the process had already mapped most of the host's 64 MiB. Its closure is the smallest in unsafe code (36 tokens).

## The prototype: `lunita` on Ubuntu and macOS

Same worker, same method, one virtual machine on each platform.

| | Ubuntu | macOS |
|---|---|---|
| **E1** `cpu`, 17 cases | 16 pass, 1 fail (`cpu-recursion-pcall`, `ok`); all ended by the runtime | same |
| **E2** `memory`, 14 cases | all pass; peak resident size at most 32.9 MB | all pass; at most 34.3 MB |
| **E3** `escape`, 27 cases | all pass; no marker created; stray check run | all pass; no marker created; stray check not run (not verified) |
| **E4** `parse` and `oversize`, 18 cases | all pass | all pass |
| **E5** crash and stray | no `crash`, no `bad_reply`, no stray process | no `crash`, no `bad_reply`; stray check not run (not verified) |
| **E6** startup, empty script, 50 runs | median 1.0 ms, p95 1.3 ms (not verified: no no-op ratio, shared host) | median 4.35 ms, p95 5.6 ms (not verified, same) |
| **E7** peak resident size | empty 11.9 MB; 1 MiB string 11.8 MB (the host's floor is 12.0 MB) | empty 2.3 MB; 1 MiB string 3.4 MB |
| Cases ended by the runtime (S0, 84) | 84 | 84 |
| Longest `cpu` case | 0.10 s | 0.13 s |
| Limits corpus (23 cases) | 23 pass; longest 0.073 s | 23 pass; longest 0.157 s |
| Limits corpus, watchdog off | 23 pass | 23 pass |
| Limits corpus, 16 ms budget: longest run | 0.018 s | 0.031 s |
| Seven `cpu` cases, 16 ms budget: longest run | 0.018 s | 0.029 s |

### The per-frame budget

The worker's budget is the argument `--budget-ms N` (the protocol has no field for it, as the limits page notes); the runs above used 16. In a stepping VM the budget is checked every step, so the overshoot is the length of one step plus the start-up and teardown of the process: 2 to 3 ms on Ubuntu and 15 ms or less on macOS (the macOS guest's start-up alone is 4 ms). A budget that the host divides between several scripts in one frame fits the same loop: the host passes the time left, or, because the VM is stackless, could stop a script at a step boundary and resume it in a later frame. Resuming was not built or tested.

### Verdicts under the criteria

- **E1:** fails, because of `cpu-recursion-pcall` (the same case as on both `mlua` runtimes; the corpus is not changed).
- **E2, E4, E7:** pass on both platforms.
- **E3, E5:** pass on Ubuntu, where the stray check ran. **Not verified on macOS**: the criteria require the stray check for them and the macOS run did not use it (it gives false flags there, see [the `mlua` page](results-mlua.md)).
- **E6:** the numbers are in the table, but the verdict is **not verified** on either platform: the criteria ask for the reference virtual machine's condition (an idle host) and a ratio against a no-op worker. The host Mac was shared with other jobs and no no-op worker was timed.
- **E8:** four crates added to the lock (`lunita`, `gc-arena`, `gc-arena-derive`, `synstructure`; `ahash`, `hashbrown`, `anyhow`, `syn` and `zerocopy` are already there at compatible versions); no C or C++, no build tool beyond Rust; no git or unknown-registry source; licences MIT or MIT-or-Apache; 53 lines added to the lock file and none removed; 213 `unsafe` tokens in the four added crates, mostly in `gc-arena` (176) and `lunita` (24). Inside the criteria's limits. The lock-file change still changes both build identities, so a pull request that took it into the repository would follow the identity plan. Supply-chain flags from [the review](../plans/lua-supply-chain-review.md) item 6 apply: the crate is weeks old, has three versions, one repository owner and a small number of downloads.

## What this does not show

- **No runtime is chosen.** `lunita` is the prototype because of what these runs showed; the decision record applies the rule, including cost and fit.
- **The other three were run with a worker written for this spike.** A different use of their interfaces could change a result, in particular `luars`'s limits (if there is a public way to install them that this spike did not find) and `piccolo`'s missing library functions (a host can add them).
- **Missing library functions hide hazards.** Seven `piccolo` and two `lunita` limits cases could not test what they were written for, and the three finalizer cases (`gc-spin-at-close`, `gc-alloc-in-finalizer`, `gc-error-in-finalizer`) ended `ok` on all four candidates, which means they did not exercise a stop; it does not show whether a finalizer ran. The fourth finalizer case, `gc-spin-in-run`, ended `limit` on all four. The tables say which.
- **The macOS runs cover `lunita` only.** The other three were run on Ubuntu only.
- **No fuzzing, no load, no stray check on macOS.** The virtual machines were otherwise idle, but the host Mac was shared with other jobs while they ran.
- **The cause of the crashes is read from the allocator message and the signal, not traced through each library.**
- **Resuming a script across frames, and the host API for tables of plain values, were not built.** Fit for the planned host surface was not measured.
