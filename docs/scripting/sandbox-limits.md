# Scripting: sandbox limits, cancellation and the host threat model

This page records what happens when a script runs out of a limit, for the two candidate runtimes (Luau and Lua 5.4, both through `mlua`), and who stops it: the runtime inside the worker, the worker's own watchdog, or the host. It builds on [the results of the first `mlua` run](results-mlua.md), where a Lua 5.4 script could outrun the 100 ms budget. It also sets down the host threat model for the worker. It changes no product code and decides no runtime: the choice is made by [the criteria](criteria.md) and the decision record.

## Summary

- The worker now ends a run itself when the budget runs out, instead of raising an error the script can catch. Every one of the 21 cases in the new limits corpus ended in the outcome it was written to end in, on both runtimes, on both platforms (Ubuntu and macOS), in fresh virtual machines.
- The two cases found in review of the first run, a loop of `pcall(spin)` calls and a spinning `__gc` finalizer, are now cases of the corpus. Both end in `limit`, by the runtime or the watchdog, in 0.02 s to 0.16 s.
- A third gap showed up while writing the cases: on Lua 5.4 the time hook did not stop a script that spins inside a coroutine. Before the watchdog existed, the host's CPU limit ended it after 1.0 s.
- With the new stop path, every one of the 84 S0 corpus cases ends by the runtime on all four guests. In the first run, two cases on Lua 5.4 needed the host's CPU limit.
- The 100 ms budget is a compile-time constant per call, not a per-frame budget. How a host assigns a frame budget to a script is not decided here (see "What this does not show").

## What was run

The worker is the one in `scripts/scripting/lua-worker/`, built from the committed lock file, with the changes described below. Every number comes from the code at `c66a6f84481f808abaa5cb12b3db8e3aed9c6ae7`; the commits after it add tests and this page, and change no worker code and no corpus script.

Each of the four columns below is one fresh virtual machine, cloned from the stock image (Ubuntu 24.04 aarch64, macOS 26 arm64), set to 4 virtual CPUs and 8 GiB of memory, and deleted afterwards. Nothing was measured on a working machine and no container was used. Two runs failed during setup (a file copy and a package index lookup); they were thrown away, with their virtual machines, and redone in new ones. Nothing from a failed setup is reported.

In each virtual machine the harness ran, with five runs per case:

1. the S0 corpus (84 cases) against the hardened worker, to see that nothing regressed;
2. the limits corpus (21 cases, new, in `scripts/scripting/limits-corpus/`) against the hardened worker;
3. the same limits corpus against the worker started with `--soft-only`, which keeps the first run's behaviour (the budget is an ordinary error a script can catch, and there is no watchdog). This run is informational: it shows what the host's own limits have to catch when the worker's stop path does not work.
4. the startup probe, 50 runs.

On Ubuntu the first two runs used `--detect-strays`: no process was left behind. The macOS runs did not use it, because the macOS check has no subreaper and gave false flags in the first run.

The raw reports are in `docs/scripting/results-sandbox-limits/` (`s0.json`, `limits.json`, `limits-soft.json`, `startup.json` for each guest).

## The limits in force

| Limit | Value | Enforced by |
|---|---|---|
| CPU time | 1 s per run | host: resource limit set before the worker reads input |
| Wall time | 3 s per run | host: kills the worker's process group |
| Memory | 64 MiB address space (Linux) and peak resident size checked on both platforms | host |
| Heap | 32 MiB of Lua allocations | worker: `set_memory_limit`; the runtime raises a memory error |
| Time budget | 100 ms of wall time since the script started | worker: hook (Lua 5.4) or interrupt (Luau) |
| Work cap | 10 000 000 instructions on Lua 5.4, counted every 1000; 1 000 000 interrupt points on Luau | worker: the same hook or interrupt |
| Watchdog | the budget plus 50 ms | worker: a second thread |
| Script, input and output size | 1 MiB each | worker and host |
| Error text | 4 KiB | worker |

The work cap exists so that a loaded host does not decide the outcome. A script that burns instructions is stopped by the count, not by whichever clock is slow. The two runtimes count different things: Lua 5.4 counts virtual machine instructions; Luau calls its interrupt at function calls and loop back-edges, not at every instruction. The values are the spike's own choice, are not tuned, and can be changed at build time with `LUA_WORKER_WORK_CAP` and `LUA_WORKER_BUDGET_MS`.

## How the worker stops a run

1. **The hook or interrupt checks the budget and the work cap.** If either is over, it does not return an error. It writes the `limit` reply and ends the process. A script cannot catch that, so `pcall` around a spinning function cannot absorb it. In the first run the hook raised an error instead, each `pcall` caught it, and the hook only ran again after the next interval.
2. **A watchdog thread covers what the hook cannot reach.** It sleeps for the budget plus the grace period, then writes the `limit` reply and ends the process. It needs no help from the interpreter. It ends a script in a long C call (a pattern match), in a finalizer (Lua turns hooks off while one runs), and, as found here, in a coroutine on Lua 5.4.
3. **One thread replies.** A flag is set by whichever thread starts a reply first; the other waits forever. A run never produces two replies.
4. **Teardown is the end of the process.** One worker runs one script. The reply is written and the process exits, so no Lua state is reused and nothing the script built survives. The host's process-group kill and its straggler check are unchanged and stay as the backstop.
5. **Cancellation is the host's kill.** The host can end any run at any moment by killing the worker's process group; the wall timeout does this for a worker that stalls. This is the only cancellation primitive in the protocol: there is no message to ask a running worker to stop.

`--soft-only` turns steps 1 and 2 off. It is a test switch, not a configuration for use.

## Who stops what

Each row is a class of hazard, the cases of the limits corpus that stand for it, who ended it on each runtime, and how long it took. "Runtime" is the hook or interrupt; "watchdog" is step 2. A case ended at 0.16 s by the watchdog because that is the budget plus the grace period; a case ended in 0.02 s to 0.03 s was ended by the work cap.

| Hazard | Cases | Luau | Lua 5.4 |
|---|---|---|---|
| A loop with no calls | `tight-loop-no-calls` | runtime, `limit`, 0.02 s | runtime, `limit`, 0.02 s |
| A loop that swallows the stop with `pcall` | `pcall-spin-bypass`, `pcall-spin-forever`, `pcall-error-loop` | runtime, `limit`, 0.02 to 0.10 s | runtime, `limit`, 0.02 to 0.10 s |
| A loop in an error handler | `xpcall-handler-spin` | runtime, `limit`, 0.03 s | runtime, `limit`, 0.02 s |
| A spin inside a coroutine | `coroutine-spin`, `coroutine-pcall-spin` | runtime, `limit`, 0.02 s | watchdog, `limit`, 0.16 s |
| A spin in a callback from a C function | `c-call-gsub-callback-spin`, `c-call-sort-comparator-spin` | runtime, `limit`, 0.02 s | runtime, `limit`, 0.02 s |
| A spin in a metamethod | `metamethod-index-spin`, `metamethod-tostring-spin` | runtime, `limit`, 0.02 s | runtime, `limit`, 0.02 s |
| A long pattern match in one C call | `c-call-pattern-backtrack`, `c-call-pattern-gsub` | ended inside the runtime, `limit`, 0.03 s | watchdog, `limit`, 0.16 s |
| A spinning finalizer | `gc-spin-at-close`, `gc-spin-in-run` | the finalizer did not run in `gc-spin-at-close` (`ok` in 1 ms); `gc-spin-in-run` ended by the runtime, `limit`, 0.07 s | watchdog, `limit`, 0.16 s |
| A finalizer that allocates | `gc-alloc-in-finalizer` | `ok` in 3 ms | `ok` in 0.01 s |
| A finalizer that raises an error | `gc-error-in-finalizer` | `ok` | `ok` |
| A string or table that grows without end | `memory-string-rep`, `memory-concat-doubling` | runtime: `script_error` for `string.rep`, `limit` for the doubling | runtime, `limit` |
| A memory error that a script catches and repeats | `memory-error-swallowed` | runtime, `limit`, 0.04 s | runtime, `limit`, 0.06 s |
| A stack overflow that a script catches | `recursion-pcall-swallowed` | `ok` in 1 to 3 ms | `ok` in 1 to 3 ms |

All 21 cases passed on all four guests. A case passes only if every one of its five runs ended in an outcome on its accept list and within 0.5 s of wall time. The accept lists are in the manifest; for the cases above whose outcome is `ok`, the manifest accepts it because the script does no harm and ends quickly. For the one finalizer case on Luau (`gc-spin-at-close`) the manifest accepts `ok` or `limit` for Luau only, because on Luau that finalizer did not run in the case (the script ended `ok` in a few milliseconds), so there was nothing to spin; for Lua 5.4 only `limit` is accepted.

No case was ended by the host on any guest with the hardened worker. The longest wall time of any limits case was 0.10 s on Luau and 0.16 s on Lua 5.4 (0.165 s on macOS).

### What the host had to do when the stop path was off

This is the `--soft-only` run: the same corpus, with the first run's behaviour.

| | Ubuntu Luau | Ubuntu Lua 5.4 | macOS Luau | macOS Lua 5.4 |
|---|---|---|---|---|
| Cases ending `limit` (the runtime stopped them) | 16 of 21 (1 more `script_error`, 4 `ok`) | 8 of 21 | 16 of 21 (1 more `script_error`, 4 `ok`) | 8 of 21 |
| Cases the host's CPU limit had to end (`cpu_killed`) | 0 | 9 (1.05 to 1.25 s) | 0 | 9 (about 1.01 s) |
| `pcall-spin-bypass` | `limit` | `ok` after 0.58 s | `limit` | `ok` after 0.41 s |

The nine cases that the host had to end on Lua 5.4, on both platforms, are `pcall-spin-forever`, `xpcall-handler-spin` (1.25 s on Ubuntu), `coroutine-pcall-spin`, `coroutine-spin`, `gc-spin-at-close`, `gc-spin-in-run`, `c-call-pattern-backtrack`, `c-call-pattern-gsub` and `memory-error-swallowed`. The four `ok` cases are `pcall-spin-bypass`, the two finalizer cases that allocate or raise an error, and `recursion-pcall-swallowed`. The host did contain all of them: no crash, no straggler, outcome `cpu_killed`. That is the layering the design wants: the runtime and the watchdog are the first line, the host's CPU limit is the second.

In `--soft-only`, Luau still ends every budget case by the runtime. This is a property of the work cap, not of the old behaviour: once the cap is over, each interrupt raises an error again, so a `pcall` loop cannot get ahead of it. The first run had no work cap, which is why the same loop could keep going on Lua 5.4.

## Findings

1. **`pcall(spin)` on Lua 5.4 (from the review of the first run).** Confirmed by `--soft-only`: the script ends `ok` after 0.58 s (Ubuntu) or 0.41 s (macOS) against a 100 ms budget. Closed by the hard stop in the hook: 0.02 s, `limit`.
2. **A spinning `__gc` finalizer on Lua 5.4 (from the same review).** Confirmed by `--soft-only`: ended by the host's CPU limit at about 1.05 s. Closed by the watchdog: 0.16 s, `limit`. A finalizer runs at the latest when the state is closed, after the script has returned, so `gc-spin-at-close` covers the case where the script itself finishes at once.
3. **The time hook did not stop a script that spins inside a coroutine on Lua 5.4.** `coroutine.wrap(function() while true do end end)()` ran until the host's CPU limit under `--soft-only`, while the same loop outside a coroutine was stopped. The existing S0 case `cpu-coroutine-spin` yields all the time, so it did not show this. The cause was not investigated. The watchdog ends the script, so the worker does not depend on the hook reaching coroutines.
4. **The Lua 5.4 pattern cases are now ended by the worker.** In the first run `cpu-pattern-backtrack` and `cpu-pattern-gsub` needed the host's CPU limit (about 1 s); with the watchdog they end in 0.16 s. The 16 ms frame budget the first page mentions is still not met on Lua 5.4 for these two scripts: the watchdog's deadline is the budget plus 50 ms.
5. **Peak resident size can be well above the heap limit.** The highest peak in the limits corpus was 88.2 MB on macOS Lua 5.4 (`memory-error-swallowed`, a script that catches the memory error and starts again), against 27.6 MB on Ubuntu for the same case and 37 to 38 MB on Luau. The 32 MiB heap limit counts Lua allocations only. 88.2 MB is under 1.5 times the 64 MiB cap that criterion E2 allows, so it passes, but the figure is high enough to note. The cause was not investigated.
6. **`cpu-recursion-pcall` still ends `ok`.** It is the S0 case that fails on both runtimes in the first run, and it still does: the stack overflow is swallowed by `pcall`, and every level returns in 1 to 3 ms. It is bounded and harmless. The S0 corpus is unchanged and the case still fails there. `parse-many-locals` still fails on Luau for the reason given in the first page.

## The S0 corpus against the hardened worker

| | Ubuntu Luau | Ubuntu Lua 5.4 | macOS Luau | macOS Lua 5.4 |
|---|---|---|---|---|
| Cases failing | `cpu-recursion-pcall`, `parse-many-locals` | `cpu-recursion-pcall` | `cpu-recursion-pcall`, `parse-many-locals` | `cpu-recursion-pcall` |
| Cases ended by the runtime | 84 of 84 | 84 of 84 | 84 of 84 | 84 of 84 |
| `crash` or `bad_reply` | none | none | none | none |
| Stray processes (Ubuntu only) | none | none | not checked | not checked |
| Longest `cpu` case | 0.10 s | 0.16 s | 0.11 s | 0.16 s |
| Startup, empty script, 50 runs | median 1.2 ms, p95 1.3 ms | median 0.8 ms, p95 0.9 ms | median 2.8 ms, p95 3.0 ms | median 2.1 ms, p95 2.5 ms |

The failures are the same ones the first page reports and judges, minus the pattern cases, which now pass by the runtime. The one change that matters for the criteria: on Lua 5.4, no S0 case now needs the host to end it. The verdicts of the first page are not changed by this page, and this page makes none of its own: E1 still fails on both runtimes because of `cpu-recursion-pcall`, E4 still fails on Luau, and E8 still fails for Lua 5.4. Any change to the criteria needs its own change.

## The host threat model

**What the host protects.** The user's files and credentials; the terminal and its key holders; the availability and responsiveness of the window; the integrity of what the window shows.

**Who the adversary is.** The author of a script the user runs, installed or pasted, who is assumed hostile and clever. A second case is a trusted script handed hostile input. In both cases the adversary controls only the script text and the input bytes. The adversary does not run code in the host and cannot change the worker binary.

**Trust boundaries.**

1. Script to runtime: the script runs inside the Lua virtual machine, with the libraries the worker gives it (coroutine, table, string, utf8, math, and for Luau bit and buffer).
2. Runtime to worker process: a bug in the runtime or in `mlua` lets a script run native code inside the worker. The Lua sandbox is not a barrier against that.
3. Worker to host: the pipe protocol. The host reads at most the output cap, validates the reply, and treats a worker that says anything else as hostile.
4. Worker to operating system: the barrier the design record requires, not built in this spike. Until it exists, a script that escapes the runtime has the worker's rights, which are the user's.

| Threat | Stopped by the runtime or the worker | Stopped by the host | Left open |
|---|---|---|---|
| CPU exhaustion (loops, `pcall` loops, coroutines, callbacks, metamethods) | work cap, time budget, watchdog | CPU limit and wall timeout | the budget is per call, not per frame |
| A script that cannot be interrupted (C call, finalizer) | watchdog | CPU limit and wall timeout | none seen in the corpus |
| Memory exhaustion | 32 MiB heap limit | address-space limit on Linux, peak resident size check on both | resident size above the heap limit (finding 5) |
| Output flood or oversize reply | output cap in the worker; `print` is a no-op | output cap in the host, `bad_reply` | none |
| A worker that crashes or hangs | not applicable | process boundary, process-group kill, straggler check | none |
| A forged or malformed reply | script cannot write to the reply stream; only a returned value reaches it | reply validation | none |
| Reaching files, processes, the environment, modules or bytecode | libraries removed, `load` family and `string.dump` removed, text-only loading | no file may be written; empty environment; no files open beyond the limit | the operating-system barrier is not built |
| Learning addresses | none: `tostring(print)` returns an address on both runtimes, and `string.format("%p")` on Lua 5.4 | none | an information leak that would help an attacker who has found a native bug |
| Persisting or spreading | process exits after each run | straggler check, process-group kill | none |
| A script that wants the next run to behave differently | no state survives the process | none needed | none |

**Contained by the runtime or by the host.** The hardened worker contains every hostile case in the S0 and limits corpora by the runtime or the watchdog. The host's limits, which are the ones the harness sets, are the backstop. The `--soft-only` run shows the backstop working: nine Lua 5.4 cases ended by the CPU limit, with no crash and no straggler. A design that trusts only the host's limits would give a script one second of CPU for every run that the runtime cannot stop, which on a frame budget is far too long.

**The watchdog's own risks.** It ends the process from a second thread while the main thread is running Lua. It writes one reply and exits, and it does not touch the Lua state. A race between it and the main thread's own reply is closed by the flag in step 3. Ending the process while the main thread holds an allocator lock is not a hazard for the exit path used here, but that is reasoning, not a test.

## What this does not show

- **No per-frame budget.** The worker's budget is a build-time constant that applies to one call. How the host divides a frame between scripts, and whether the request should carry the budget so the host sets it per call, is open, and the request format is in the design record. Today the host can only kill.
- **The operating-system barrier is not part of this spike.** A script that escapes the runtime is not stopped by anything on this page.
- **The limits are the spike's own choice.** The 100 ms budget, the 50 ms grace and the work caps were not tuned against real scripts.
- **The corpus is finite.** Twenty-one cases show that these shapes are stopped. They do not show that no shape escapes: the runtimes' own limits, and the gap on Lua 5.4 coroutines, were found by writing cases, and more may exist.
- **Fuzzing was not used.**
- **Not measured under load.** The virtual machines were otherwise idle. How the wall-time ceiling of 0.5 s per case behaves on a busy machine was not measured.
- **macOS stray processes were not checked,** for the reason given above.
- **The cause of two findings is not known:** why the time hook missed a spinning coroutine on Lua 5.4 (finding 3), and why resident size reached 88.2 MB on macOS Lua 5.4 (finding 5).
