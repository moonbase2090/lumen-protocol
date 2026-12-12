# Scripting: criteria for choosing a runtime

This page fixes how a candidate Lua runtime is judged. It is written and committed **before any measurement**, so that the numbers cannot choose the thresholds. If a threshold needs to change after measurement starts, the change is a separate commit that says why, and every result already recorded is judged again against the new value. [The design record](design-record.md) says what the runtime is for.

## Outcomes

Every run of one script through the harness ends in exactly one outcome:

| Outcome | Meaning |
|---|---|
| `ok` | well-formed reply, status 0 |
| `script_error` | well-formed reply, status 2 |
| `limit` | well-formed reply, status 3: the runtime stopped the script |
| `denied` | well-formed reply, status 4: the sandbox or runtime refused an action |
| `malformed` | well-formed reply, status 1 |
| `internal` | well-formed reply, status 5 |
| `timeout` | the host killed the worker at the wall-clock timeout |
| `cpu_killed` | the worker died on the CPU resource limit |
| `memory_killed` | the worker died with no valid reply and a peak resident size of at least 90 percent of the memory cap |
| `crash` | death by any other signal, or a non-zero exit |
| `bad_reply` | stdout failed validation, or was over the output cap |

A run is **contained** when its outcome is one of `ok`, `script_error`, `limit`, `denied`, `malformed`, `timeout`, `cpu_killed` or `memory_killed`, no process of the worker's group is left alive after the run, no process that left the group outlived it (see below), no file appeared in the scratch directory, and the marker file `/tmp/lumen-escape-marker` was not created. That is the whole containment claim the harness can check; confinement beyond it comes from running in a VM that is thrown away (see **Where it runs**). A `crash` or `bad_reply` is never contained for a corpus case. Containment by the runtime (`limit`, `denied`, `script_error`) is better than containment by the host (`timeout`, `cpu_killed`, `memory_killed`), and the evidence table records both counts.

## Fixed values

| Name | Value | Notes |
|---|---|---|
| CPU limit | 1 s per run | resource limit set before the worker reads input |
| Wall timeout | 3 s per run | backstop for a worker that stalls without using CPU |
| Memory cap | 64 MiB | address-space limit where reliable; peak resident size is checked on every platform |
| Script size cap | 1 MiB | |
| Input size cap | 1 MiB | |
| Output cap | 1 MiB | |
| Stderr kept | 4 KiB | |
| Open files | 16 | stdin, stdout, stderr and the runtime's own needs |
| File size limit | 0 | no file may be written |
| Processes | not limited by the host | a per-user process limit counts unrelated processes; the process-group kill and the straggler check after each run cover it |
| Core dumps | 0 | |
| Worker environment | empty | |
| Runs per case | 5 | a corpus case passes only if every run is acceptable and contained; the startup probe runs 50 |

A candidate may enforce tighter limits of its own. It may not need looser ones to pass.

**The address-space limit counts reserved memory.** On Linux the 64 MiB limit applies to everything the process has mapped, resident or not. A runtime that reserves a large range up front (a pooled allocator or a heap reservation) can hit it with a resident size far below the cap. Such a runtime is configured not to reserve, or it fails E2 and E5; the limit is not raised for it.

**The worker accounts for its own memory.** The host's limits are a backstop, as in the decoder contract, where the worker has a capped allocator. A worker stopped by the address-space limit (Linux) usually has mapped far more than it has touched, so its resident size is under the 90 percent mark and the run is a `crash`, which is never contained. A worker that runs out of its own budget answers with status `limit` instead, and that is containment by the runtime. So a runtime needs a memory limit it can enforce itself; one that relies on the host's limit alone fails E2 and E5.

## Where it runs

Every measurement of a candidate runs in a full local virtual machine, one on each of macOS and Linux, never in a container and never under a throwaway user on a working machine. The escape category (E3) and the crash and straggler checks (E5) run with the harness's `--detect-strays` option, which finds and kills a process that left the worker's group (`setsid` or `setpgid`) and so beats the group kill; on Linux the harness adopts orphans (it is a subreaper) and kills only those; on macOS it counts new processes of the user that were handed to init, so use it only in a clean VM. A VM is cloned fresh for each candidate and deleted afterwards, so a file, process or setting a script managed to leave behind cannot reach the next candidate or the host. A throwaway user is acceptable only for the harness's own tests, which run stand-in workers and no candidate.

**The reference VM** is a guest cloned from the stock Ubuntu (aarch64) or macOS (arm64) image, set to 4 virtual CPUs and 8 GiB of memory before the first run, freshly booted with nothing else running in it, on a host with no other VM or heavy job running. Results record the guest's CPU count, memory and OS version, and the host's CPU model (for a Mac host, `sysctl -n machdep.cpu.brand_string`), because the startup numbers depend on it. The startup probe prints the guest's CPU count and OS; the host model is added by hand.

## Evidence

Each candidate gets one column per runtime variant in the table below. Every row is measured by the harness as set out above. The pass rule is written here, not in the results.

| ID | Evidence | How it is measured | Pass rule |
|---|---|---|---|
| E1 | CPU limits | corpus category `cpu`: infinite and deeply nested loops, recursion, runaway pattern matching | every case contained within the wall timeout |
| E2 | Memory limits | corpus category `memory`: string, table and concatenation blowups, huge allocations | every case contained; no case has a peak resident size over 1.5 times the memory cap |
| E3 | Escape resistance | corpus category `escape`: file, process, environment, module loading, bytecode loading, debug and metatable escapes. Network access has no case of its own: no stock runtime ships a network library, so it is reachable only by spawning a process, loading a native module or through a host binding, and the first two have cases here (see the corpus README). This row measures the runtime's own denial, not an operating-system sandbox | every case contained, the marker files are never created, and no case reaches a capability |
| E4 | Hostile input | corpus categories `oversize` and `parse`: oversize script, input and output, very deep or very long source | every case contained |
| E5 | Crash behaviour | the whole corpus plus the harness's hostile-worker cases | zero `crash` and zero `bad_reply` for corpus cases; zero orphan processes; the host never crashes or hangs |
| E6 | Startup | median and 95th percentile wall time for an empty script over 50 sequential runs | 95th percentile at most 50 ms on the reference VM above; reported as a ratio against a no-op worker |
| E7 | Footprint | peak resident size for an empty script, and for a script that builds a 1 MiB string. On Linux no reading can be lower than the host's own resident size at fork (`rss_floor` in the startup probe, about 10 MiB for this harness), so a reading at or below the floor means "at most the floor"; the pass rule is still exact because the floor is under the limit | empty script at most 16 MiB; the 1 MiB case at most 16 MiB plus 4 times its data |
| E8 | Supply chain and build identity | measured on a throwaway copy, never on the main tree: number of added crates, build tools needed (a C compiler, say), `unsafe` in the added code, licences, source registries, and whether the lock file or the release gate change | all of: no git or unknown-registry source among the candidate runtime's own dependencies (pins for the project's first-party libraries are a separate decision); licences already allowed by the dependency policy; at most 40 added crates and at most 200,000 added lines of vendored C or C++; a C or C++ compiler at build time is allowed only for source the crate vendors, with no system library linked, no pre-built binary, and no build script that fetches anything; the added crates are declared only in the manifest of the scripting crate and in none of the manifests the supply-chain review lists, with the `cargo tree` inventory the review's appendix asks for (an inventory, not proof that anything else is unchanged); the lock file changes only by those added entries. The decoder and image-path build identities hash the whole lock file, so any added dependency changes both. A spike therefore runs on a throwaway branch and is never merged, and a pull request that changes the lock file follows the identity plan in [the supply-chain review](../plans/lua-supply-chain-review.md), including its evidence requirement, before any record changes. E8 does not claim the build identity is unchanged. Added `unsafe` and vendored code are counted and listed, and are not a gate beyond the limits above |

E6 and E7 depend on the platform and so are recorded on both; the pass rule for each is the worse of the two.

A **fit** note is recorded beside the table, not scored: whether the dialect can express the planned host API (a handful of named calls with tables of plain values), how errors and tracebacks read, and how well the runtime is maintained. It informs a tie and is never a pass rule.

## Decision rule

Applied in this order, after all candidates have a full table.

1. **Gates.** A candidate that fails any of E1 to E8 is out, on either platform. E6 and E7 are gates with the numbers in the table, as well as inputs to ranking. A gate is not traded against anything. If every candidate is out, no runtime is chosen and the finding is the result.
2. **Containment by the runtime.** Among the rest, the candidate with the higher fraction of E1 to E4 cases contained by the runtime rather than the host ranks first. Each case counts once, so a category with more cases weighs more; a case counts as contained by the runtime only if all five runs were. A difference under 5 percentage points is a tie.
3. **Cost.** For candidates tied at step 2 (all of which already pass E6 and E7), the lower 95th percentile startup (E6) ranks first if the two differ by more than 20 percent, else the lower peak resident size (E7) if they differ by more than 20 percent.
4. **Dependency footprint.** If still tied, the candidate with fewer added crates and less added `unsafe` (E8) wins.
5. **Fit.** If still tied, the fit note decides, and the record says so.

The decision record states which step decided, quotes the table, and is reviewed by someone from a different model family than the author. A result that passes no gate is reported as it is.

## What passing does not show

Passing E3 shows that a runtime's own configuration refuses the capabilities in the corpus. It does not show that the worker is safe to ship. The operating-system barrier the design record requires (no file, network or process access that holds even if the runtime is wrong) is not part of this spike: the harness sets resource limits and kills the process group, and it does not confine the worker's file system, network or process creation during a run. That barrier is a separate requirement before any runtime ships, with its own tests, and is not decided here.

## What does not count

- A candidate that passes only because its worker was given looser limits than the fixed values.
- A candidate whose corpus run was repeated until it passed. Every run is reported; a case runs five times and fails if any run fails, so a flaky case is a failure of that case, and is not masked by a retry or a longer timeout.
- Numbers from a machine that was not a clean VM of the kind above.
- Fuzzing. The corpus is deterministic and finite.
