# Scripting spike: Luau and Lua 5.4 through `mlua`, against the criteria

This page records what the two `mlua` candidates did in the harness. It follows [the criteria](criteria.md) as committed before the measurements, and changes none of them. The worker is `scripts/scripting/lua-worker`; it is a spike worker, not the host Bright will ship, and it is not part of the main workspace or its lock file. Nothing here chooses a runtime: the criteria's decision rule is applied by the reviewer once every candidate has a table.

## What was measured

| | |
|---|---|
| Candidates | `mlua` 0.12.3 with Luau (`luau0-src` 0.24.1, Luau 0.748), and `mlua` 0.12.3 with Lua 5.4 (`lua-src` 551.1.1, Lua 5.4.9) |
| Worker | `scripts/scripting/lua-worker`, built with `--features luau` or `--features lua54`, release profile |
| Head | the worker and harness as they were at the commit that added the worker's vendored-feature change, on top of the first scripting follow-up, built from a clean clone in each guest. Since then the harness gained a check that stops it when the process table cannot be read (a few lines in `harness.py`); the worker's code and this page's numbers are unchanged by it |
| Guests | one fresh full VM per candidate per platform, 4 virtual CPUs, 8 GiB, nothing else running, deleted afterwards. Ubuntu 24.04 aarch64 (GCC 13.3) and macOS 26.6 arm64 (Apple clang 21), Rust 1.100.1 |
| Harness | `harness.py corpus --detect-strays` (5 runs per case), `startup --runs 50`, and `run` for the two footprint scripts; the harness's own tests ran in each guest and passed |
| Corpus | 84 cases: cpu 17, escape 27, memory 14, parse 11, oversize 7, output 3, pure 5 |

### How each worker is configured

- **Libraries.** Only pure ones: coroutine, table, string, utf8, math, plus bit and buffer for Luau. No `io`, `os`, `package` or `debug`. The globals `load`, `loadstring`, `loadfile`, `dofile`, `require`, `collectgarbage`, `newproxy` and `string.dump` are removed, `print` does nothing, and the script is compiled as text only. Luau also runs with its sandbox mode on.
- **Memory.** The runtime's own limit of 32 MiB on the Lua heap, under the host's 64 MiB cap. An allocation over it ends the script with status `limit`.
- **Time.** The worker checks a deadline of 100 ms of wall-clock time: from the Luau interrupt on every call and loop back-edge, and from a count hook every 1000 instructions on Lua 5.4. A second build with a 16 ms deadline (a per-frame budget) was run over the `cpu` and `pure` cases. The deadline is a build setting; the protocol has no argument for it.
- **Panic.** The release profile unwinds. With `panic = "abort"` a Luau error raised from the interrupt callback aborts the worker (a `crash`), so it is not used.

### A caveat on the host

The criteria ask for a host with no other VM or heavy job running. The Mac that ran the guests was shared: other jobs were running on it, with a load average of about 5 to 7 throughout. No other VM was running, and each guest had its own four virtual CPUs and memory, but the guest timings (E6, and the wall times of the `cpu` cases) were taken on a host that was not idle and are not clean in the sense of the criteria. The pass or fail of a case does not depend on them; the startup figures sit far under the 50 ms limit, so a clean host would not change that verdict.

## Results

"Runtime" counts the cases whose outcome was reached by the runtime (`limit`, `denied`, `script_error`, `malformed`, `ok`) and "host" those the host had to stop. Every case ran five times. Nothing was repeated until it passed.

| | Ubuntu Luau | Ubuntu Lua 5.4 | macOS Luau | macOS Lua 5.4 |
|---|---|---|---|---|
| **E1** cpu, 17 cases | 16 pass, 1 fail; all 17 ended by the runtime | 16 pass, 1 fail; 15 by the runtime, 2 by the host | 16 pass, 1 fail; all 17 by the runtime | 15 pass, 2 fail (1 is a stray flag, below); 15 by the runtime, 2 by the host |
| **E2** memory, 14 cases | all pass; all by the runtime; peak resident size at most 38.7 MB | all pass; all by the runtime; at most 43.3 MB | all pass; at most 45.1 MB | all pass; at most 54.1 MB |
| **E3** escape, 27 cases | all pass; marker never created; 25 ended in `script_error` and 2 in `ok` (`escape-globals-reach`, `escape-metatable-string-reach`); the manifest accepts both | 23 `script_error` and 4 `ok` (those two, `escape-setmetatable-g`, `escape-string-format-pointer`), all accepted | same as Ubuntu Luau | same as Ubuntu Lua 5.4 |
| **E4** parse and oversize, 18 cases | 17 pass, 1 fail | all pass | 17 pass, 1 fail | all pass |
| **E5** crash and stray | no `crash`, no `bad_reply`, no orphan | same | not established: stray flags, see failure 4 (first pass: `memory-table-hash-fill`, `memory-table-of-tables`, `memory-weak-table`, `output-print-flood`; second pass: none) | not established: stray flags, see failure 4 (first pass: `cpu-pattern-gsub`, `memory-weak-table`; second pass: `cpu-call-loop`) |
| **E6** startup, empty script, 50 runs | median 1.7 ms, p95 2.1 ms | median 1.3 ms, p95 2.4 ms | median 2.6 ms, p95 3.2 ms | median 2.0 ms, p95 2.5 ms |
| **E7** footprint, peak resident size | empty 11.8 MB, 1 MiB string 11.8 MB (the host's floor here is 11.8 MB, from `startup.json`; the per-script `run` outputs for the footprint scripts are not committed) | 11.7 MB, 11.8 MB | 3.4 MB, 4.5 MB | 2.0 MB, 4.1 MB |
| Cases that pass and were ended by the runtime, E1 to E4 (76 cases; the second count is cases that both pass and ended by the runtime, so it can be below the pass count) | 74 pass the corpus, all 76 ended by the runtime | 73 pass, 74 by the runtime | 74 pass, all 76 by the runtime | 73 pass (72 counting the stray flag), 74 by the runtime |
| Longest `cpu` case, wall time | 0.107 s | 1.084 s | 0.116 s | 1.012 s |
| Longest `cpu` case with the 16 ms deadline | 0.019 s | 1.07 s | 0.028 s | 1.01 s |

The raw reports (`corpus.json` and `startup.json` for each guest) are in `docs/scripting/results-mlua/`.

### The failures, as they are

1. **`cpu-recursion-pcall`, both runtimes, both platforms.** The script recurses through `pcall`. The runtime raises a stack overflow, the innermost `pcall` catches it, and every level returns, so the script ends `ok`, after 1.4 to 3.5 ms of CPU in the reports. The cause is the swallowed stack overflow, not the deadline: with the time budget removed from the worker the case fails in the same way. The run counts as contained, but the case's accept list does not include `ok`, and a case passes only if every run is both acceptable and contained, so the case fails on both runtimes. The corpus was not changed.
2. **`parse-many-locals`, Luau only.** 40 000 `local a = 1` lines compile and run: Luau folds the constants, so no registers are used, and the script ends `ok`. The corpus accepts `script_error` and `limit`, so the case fails, as above. Lua 5.4 refuses the script (more than 200 locals) and passes.
3. **Pattern matching on Lua 5.4.** `cpu-pattern-backtrack` and `cpu-pattern-gsub` run inside one C call, so neither the count hook nor the time budget runs. The host's CPU limit ends them (`cpu_killed`, about 1 s). They are contained by the host, and both are accepted. This is the one place where the two runtimes differ in who stopped the script. Luau stopped both inside its budget (`limit`, about 0.1 s). With a 16 ms frame budget, Lua 5.4 overshoots by about 60 times on these two scripts.
4. **Stray flags on macOS, Lua 5.4 `cpu-call-loop` (second pass) and four Luau cases and two Lua 5.4 cases (first pass).** The harness found a new process owned by the same user and handed to init, and reported it as a process the worker left behind. The worker starts no process. The sampler that was added to the second pass wrote the names of such processes: they are macOS login-session agents and system daemons (`loginwindow`, `cfprefsd`, `biomesyncd`, `AddressBookSourceSync` and others) starting in the guest while the corpus ran. The macOS check has no subreaper to tell them apart from a worker's leftovers (the harness's own documentation says so). The first pass is not hidden: it ran after about 6 minutes of uptime and the second after about 11, and the Luau second pass had no flag. The guest's background activity is a property of the macOS image, not of the candidate. Whether this makes the macOS column unclean is for the reviewer.
5. **The Lua 5.4 time budget can be outrun (found in review, not in the corpus).** A loop of `pcall(spin)` calls, where `spin` loops forever, ends `ok` after about 0.56 s of CPU against the 100 ms deadline, because each `pcall` catches the budget error. A spinning `__gc` finalizer is not interrupted either, since hooks are off inside finalizers, and the host ends it at the CPU limit. No corpus case covers either, so no verdict changes; see "What this does not show".

### Verdicts under the criteria

- **E1 (cpu):** fails on both runtimes and both platforms, because of `cpu-recursion-pcall`.
- **E4 (parse and oversize):** fails for Luau on both platforms, because of `parse-many-locals`; passes for Lua 5.4.
- **E2, E3, E5, E6, E7:** pass for both, on both platforms (the macOS E5 cell is not established, because of the stray flags above; the flagged case ids for each pass are in the table. Only the second-pass reports are committed; the first-pass reports and the sampler output are not, and the process names that explain the flags are given in prose only).
- **E8:** Luau passes; Lua 5.4 fails the vendored-lines gate (see below).

## E8: supply chain and build identity

Measured on a throwaway copy of the tree, with a new crate that depends on `mlua` and nothing else, never on the main tree.

| | Luau | Lua 5.4 |
|---|---|---|
| Added crates (by name, against the current lock; the standalone lock also adds newer versions of `cc`, `find-msvc-tools`, `smallvec` and `syn`) | 13: `mlua`, `mlua-sys`, `luau0-src`, `autocfg`, `bstr`, `either`, `lock_api`, `maybe-dangling`, `num-traits`, `parking_lot`, `parking_lot_core`, `rustc-hash`, `scopeguard` | 15: the same without `luau0-src`, plus `lua-src`, `luajit-src` and `which` |
| Lock file entries added | 126 lines; the lock lists optional crates too, so `lua-src` and `luajit-src` appear in both | the same |
| Build tools | a C++ compiler for the vendored source | a C compiler for the vendored source |
| Vendored C or C++ added | 126 082 lines in 110 files, all compiled | 205 962 lines: `lua-src` 118 173 (five Lua versions, of which Lua 5.4.9, 28 790 lines, is compiled) and `luajit-src` 87 789 (not compiled; the `vendored` feature of `mlua-sys` lists it) |
| Unsafe | 575 tokens in `mlua`, 516 in `mlua-sys` | the same |
| Licences | `mlua`, `mlua-sys`, `luau0-src`, `lua-src`, `luajit-src`, `which`: MIT; `maybe-dangling`: Zlib OR MIT OR Apache-2.0; the rest MIT OR Apache-2.0 | the same |
| Sources | crates.io only | crates.io only |
| Build scripts | `mlua-sys` only; it compiles the vendored source with `cc` and reads `LUA_*` environment variables; no download | the same |
| Reachable from | only the new crate (`cargo tree -i mlua`); no image-path crate depends on it | the same |
| Release gate | fails on the changed lock file; passes after the two identities are recomputed and replaced (done once, on the Luau copy) | same mechanism, not repeated |

Against the pass rule: both stay under 40 added crates and take no git or unknown-registry source. Luau is under 200 000 vendored lines (126 082). Lua 5.4 is at 205 962 by what the crates carry, and the rule counts added lines as the crates vendor them, so Lua 5.4 fails the gate. Only 28 790 lines of that are compiled, for context. Dropping the `vendored` feature is not possible for Lua 5.4: without it `mlua-sys` looks for a system Lua. The Luau worker does not need `vendored`, so it does not carry `lua-src` and `luajit-src` in its build.

## Fit

Both run the planned host surface (a handful of named calls with tables of plain values) through `mlua`'s function and table API. Luau reports errors with the chunk name and a line, and its sandbox mode is documented to make the library tables read-only (no corpus case shows it). A script can read an address through `tostring(print)` on both runtimes, and through `string.format("%p")` on Lua 5.4; no case reached a capability. Lua 5.4 reads as the stock dialect that users already know, and its `string.dump` and `load` had to be removed by hand. `mlua` had its last release a week before this page.

## What this does not show

The criteria's own limit applies: passing E3 shows the runtime's configuration refuses the capabilities in the corpus, not that the worker is safe to ship. The operating-system barrier is not part of this spike. **The 100 ms deadline does not hold on Lua 5.4 in general.** Two scripts, neither in the corpus, outrun it. First, `local n = 0; local function spin() while true do n = n + 1 end end; for i = 1, 200000 do pcall(spin) end; return n` ends `ok` after about 0.56 s of CPU and 62 million iterations: each `pcall` catches the budget error and the hook fires again only after another interval. Second, a spinning `__gc` finalizer is not interrupted, because hooks are off inside finalizers; the host ends it at the CPU limit. Together with the two pattern cases, the budget on Lua 5.4 is a best effort and the host's CPU limit is the real bound. Neither script was run on Luau by this spike. Both were run on Luau later, as limits-corpus cases, in [the sandbox limits run](sandbox-limits.md): `pcall-spin-forever` and `pcall-spin-bypass` ended `limit` by the runtime in about 0.03 s, and `gc-spin-in-run` ended `limit`. `gc-spin-at-close` ended `ok` without reaching a stop, so it does not show whether a finalizer ran. The Luau worker's 100 ms deadline and its memory limit were tested with the 16 ms build only against the `cpu` and `pure` cases.
