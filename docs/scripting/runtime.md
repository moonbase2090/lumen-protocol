# Scripting: the runtime is Luau through `mlua`

Bright's scripts run on **Luau, through `mlua`**: the worker in `scripts/scripting/lua-worker`, built with its `luau` feature (`mlua` 0.12.3, `luau0-src` 0.24.1, Luau 0.748). The Lumen maintainers adopted Luau via `mlua`, for these technical reasons from the spike results:

- **Budget enforcement at a per-frame budget.** With a 16 ms budget, the longest `cpu` case ended in 0.019 s on Ubuntu and 0.028 s on macOS ([results](results-mlua.md)). The interrupt runs at every function call and loop back-edge, so the budget holds inside the script's own code.
- **Runaway scripts are stopped.** All 21 cases of the limits corpus ended in their expected outcome on both platforms, contained by the runtime itself without the watchdog; the stopped ones ended in 0.012 s to 0.105 s. They include a `pcall` loop around a spin and a finalizer that spins ([sandbox limits](sandbox-limits.md)).
- **The supply-chain checklist (E8) passes.** 13 added crates, 126,082 vendored C++ lines (under the 200,000 limit), crates.io only, and no download at build time ([results](results-mlua.md)).

This note takes the place of the decision record that [the criteria](criteria.md) describe. No other runtime is compared here.

## How the decision relates to the criteria's gates

The criteria's decision rule makes every one of E1 to E8 a gate: a candidate that fails any of them, on either platform, is out. Measured against the committed results, Luau does not clear that rule. It **fails E1** (`cpu-recursion-pcall`) and **E4** (`parse-many-locals`). E3 and E5 are not established on macOS, and E6 is not verified (table below). The maintainers adopted Luau without applying the decision rule, gates or ranking, for the reasons above. This note does not claim that Luau passed the criteria.

What the two failures are:

- **Both are a script that ended `ok`** where the case's accept list did not allow `ok`. In every recorded run the runtime ended the script itself, within a few tens of milliseconds, with no stray process. Neither is a run that escaped, crashed, or was stopped only by the host.
- **E1, `cpu-recursion-pcall`.** The runtime's stack limit stopped the recursion, and the script's own `pcall` caught the overflow error, as Lua defines it to. A proposed change to the criteria accepts `ok` for this case, with its reasons. It is not merged, so E1 still fails as recorded.
- **E4, `parse-many-locals`.** Luau's compiler gives no register to a constant local and reuses the register of a local that is no longer used. So the script never reaches Luau's limit of 200 live locals, which is real: a script with 300 live locals is refused at compile time. A proposed change accepts `ok` for this case and adds one whose locals stay live. It is not merged either, so E4 still fails as recorded.

If both changes merge, the recorded runs are judged again under them; until then, the verdicts in the table stand.

## Where Luau stands against the criteria

From the committed results, on Ubuntu 24.04 aarch64 and macOS 26 arm64, each in fresh virtual machines:

| | Result | Source |
|---|---|---|
| E1 cpu | **Fails**, on `cpu-recursion-pcall` only: a stack overflow is caught by `pcall` and the script ends `ok` in a few milliseconds, an outcome the case does not accept. A proposed criteria change accepts it; it is not merged. | [results](results-mlua.md) |
| E2 memory | Passes. Every case ended by the runtime; peak resident size at most 45.1 MB. | [results](results-mlua.md) |
| E3 escape | Passes. No marker created, no capability reached. The stray check is clean on Ubuntu. On macOS it flagged login-session agents, so it is not established there. | [results](results-mlua.md) |
| E4 parse and oversize | **Fails**, on `parse-many-locals` only: 40,000 locals, each dead after its line, compile and run (`ok`), because Luau does not hold a register for a constant or dead local. A proposed change accepts `ok` there and adds a live-locals case; it is not merged. | [results](results-mlua.md) |
| E5 crash and stray | Passes on Ubuntu. Not established on macOS, for the same stray flags as E3. | [results](results-mlua.md) |
| E6 startup | p95 2.1 ms (Ubuntu) and 3.2 ms (macOS), far under 50 ms. Taken on a shared host with no no-op ratio, so not verified in the criteria's sense. | [results](results-mlua.md) |
| E7 footprint | Passes on both platforms. | [results](results-mlua.md) |
| E8 supply chain | Passes: 13 added crates, 126,082 vendored C++ lines (under the 200,000 limit), crates.io only, no download at build time. | [results](results-mlua.md) |
| Limits | All 21 cases of the limits corpus end in their expected outcome on both platforms, contained by the runtime itself. That includes a `pcall` loop around a spin and a finalizer that spins. | [sandbox limits](sandbox-limits.md) |

## What is still open

- **The two criteria changes** for `cpu-recursion-pcall` (E1) and `parse-many-locals` (E4), proposed and not merged. Until they are, Luau fails E1 and E4 as recorded.
- **The lockfile.** `mlua` and Luau enter the workspace's `Cargo.lock` only through a pull request that follows [the supply-chain review](../plans/lua-supply-chain-review.md), including its build-identity plan.
- **The operating-system barrier** around the worker, which the design record requires before anything ships. It is separate from the runtime's own refusals.
- **The macOS stray check (E3, E5) and a clean E6 ratio.** Until they are measured, those gates are not established.
