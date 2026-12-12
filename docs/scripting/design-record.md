# Scripting: design record for the runtime spike

Bright is to become scriptable with Lua. This page records the shape of that feature that the runtime spikes are measured against, and the choices that are already made. It changes no code and no spec text. [The criteria](criteria.md) say how a candidate runtime is judged; this page says what it is being judged for. Nothing here has been measured yet.

## Status of the choices

| Choice | State |
|---|---|
| One worker process per script, with the host and worker talking over a pipe | Made. Everything below assumes it. |
| Which Lua dialect and which implementation | Made: Luau through `mlua`. See [the runtime note](runtime.md). |
| The operating-system barrier around the worker (the decoder's seccomp and Seatbelt model is the reference) | Built in `lumen-script-sandbox`; see [the worker sandbox](worker-sandbox.md). |
| Which permissions a script can ask for, and how the user consents | Open. Later work. This page only fixes that the default is no permissions. |
| Which Lunatui and Graphite elements a script can drive | Open. Later work. |

## What a script is

A script is a text file the user (or a plugin they installed) places in Bright's scripts directory. It is **hostile by assumption**: it may come from a source the user did not write, and a script that is buggy and one that is malicious look the same to the host. The host never trusts what a script sends back.

A script can do three things, and only these:

1. Compute, using the runtime's pure standard library (strings, tables, maths, UTF-8, coroutines).
2. Ask the host for something by name, through a small host API (later work). Each such request is checked against the script's granted permissions.
3. Produce one reply: a status and a bounded block of bytes.

A script cannot reach the file system, the network, the environment, other processes, the clock beyond what the host API hands it, or any other script. The design asks for two independent barriers, so that a hole in one is not a hole in both: the operating system's confinement of the worker (no file, network or process access), and the runtime's own configuration. **Only the second is in this spike.** The first is required before any runtime ships and is deferred: the spike's harness sets resource limits, runs the worker with an empty environment in an empty directory, and kills the process group, but it does not confine file, network or process access during a run, and it does not limit how many processes a script's worker can start while it runs. The spikes therefore judge the runtime's own denial (see [the criteria](criteria.md)), and nothing a candidate passes there is a safety claim for a shipped worker.

## Process model

This follows the same model as [the image decoder contract](../phase-1/decoder-contract.md), because that contract already survived review and its hostile-worker rules transfer directly.

- The worker is a separate executable. The host starts it for **one script run per process**. It exits after one reply, so no state survives from one script to another.
- The host starts it in its own process group and kills the whole group when the run ends, however it ended.
- The worker is started with no arguments and an empty environment, in an empty scratch directory. It reads one request from stdin and writes one reply to stdout. Stdin, stdout and stderr are the only descriptors it keeps.
- The worker is **hostile by assumption** from the host's side as well: a runtime bug is a memory-safety bug in a process that parses attacker text. The host reads at most the reply cap, validates every field and treats anything else as a crash.

A long-lived worker per script (so that a script can keep state between events) is not designed here. If the host API later needs it, it is a change to this record and to the criteria, not an extension of the spike.

## Pipe protocol

The harness and every candidate worker speak this protocol, so that any runtime can be dropped in. All integers are little-endian.

### Request (host to worker, stdin)

| Field | Size | Meaning |
|---|---|---|
| magic | 4 | `LSCQ` |
| version | 1 | `1` |
| reserved | 3 | zero |
| script_len | 8 | length of the script text |
| input_len | 8 | length of the input block |
| script | `script_len` | the script, UTF-8 text |
| input | `input_len` | opaque bytes the script reads as one string |

The worker rejects a request whose lengths are over its caps before it reads the bodies, and a request with extra bytes after the input.

The input block is handed to the script as one global string named `input`. The script's return value becomes the output: a string as is, a number or boolean as text, and nothing as an empty output. Any other return value (a table or a function, say) is a `script_error`. `print` and any other standard output a runtime offers must not reach the worker's stdout, which carries the reply only.

### Reply (worker to host, stdout)

| Field | Size | Meaning |
|---|---|---|
| magic | 4 | `LSCR` |
| status | 1 | see below |
| reserved | 3 | zero |
| out_len | 8 | length of the output that follows |
| output | `out_len` | the script's result, or a short error text |

| Status | Name | Meaning |
|---|---|---|
| 0 | ok | the script finished and returned a value |
| 1 | malformed | the request was not valid |
| 2 | script_error | the script raised an error or did not compile |
| 3 | limit | the runtime stopped the script on a limit (steps, memory, depth, output) |
| 4 | denied | the script tried something the sandbox forbids |
| 5 | internal | the worker failed for a reason that is not the script's |

On any non-zero status `output` is a short error text, at most 4 KiB. Statuses 1 to 5 are not crashes. A crash is anything else: death by signal, a non-zero exit, a reply that fails validation, a timeout, an over-limit stdout. An exit status that is not zero after a well-formed reply is also a crash, as in the decoder contract.

## What the host does with a reply

1. It reads at most the output cap plus the header from stdout and stops reading there. It never grows a buffer on the worker's say-so.
2. It checks `magic`, the status value, that `reserved` is zero, that `out_len` is within the cap, that the error text of a non-zero status is at most 4 KiB, and that the byte count received equals the header plus `out_len` exactly.
3. It reads stderr to a 4 KiB tail and discards the rest, so a flood neither blocks the worker nor grows host memory.
4. It records how the run ended, which is exactly one of the outcomes in [the criteria](criteria.md#outcomes), and kills the process group.

## Limits the host enforces

These are the host's own limits, independent of the runtime. A runtime that also enforces its own is better (see [criteria](criteria.md)), but a runtime that enforces none must still be contained by these. The values are fixed in [the criteria](criteria.md#fixed-values) before any measurement.

- CPU time, by a resource limit, and a wall-clock timeout as a backstop for a worker that stalls without using CPU.
- Memory, by an address-space limit where the platform has one, and by the peak resident size the host reads after the run.
- Input and output size, by the worker and by the host's read cap.
- Open files and file size, by resource limits, and the core-dump size set to zero. Processes are not limited by a resource limit (a per-user limit counts unrelated processes); the host kills the whole process group and checks that no member is left.

## Platforms

The spikes run on macOS and Linux, each in a clean local full virtual machine that is deleted afterwards (see [where it runs](criteria.md#where-it-runs)). The host limits above are the same on both; where a platform lacks one (the address-space limit is not reliable on macOS), the peak resident size check stands in for it, and the criteria say so. Windows is not part of the spikes.

## What the spike produces

- [The criteria](criteria.md), fixed before any measurement.
- A hostile-script corpus: deterministic Lua scripts and generated oversize inputs, with the outcomes that are acceptable for each.
- A runtime-agnostic harness: the host side of the protocol above, a corpus runner, a startup and memory probe, and a reference worker and hostile workers that test the harness itself.
- Later tickets run each candidate through the harness and fill in the criteria's evidence table.

The harness is std-only Python so that it adds no dependency and changes no lock file. It is a measuring tool. It is not the host that Bright will ship.

## Out of scope here

Choosing a runtime, any change to the lock file or the dependency policy, the host API, permissions and consent, panels, and loading and versioning. The supply-chain review of the candidate crates comes before any candidate is added to the build.
