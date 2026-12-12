# Scripting: the operating-system barrier around the script worker

The [design record](design-record.md) asks for two independent barriers around a script: the runtime's own denial and the operating system's confinement of the worker process. This page is the second. The code is the `lumen-script-sandbox` crate. It does not depend on which runtime the worker embeds; the runtime is Luau through `mlua`, and the worker for it calls this crate the same way any worker would.

It follows [the image decoder's sandbox](../phase-1/decoder-contract.md#limits-and-the-sandbox) and differs from it only where a script runtime needs something the decoder does not.

## What the worker does

The worker calls `ffi_sandbox::enter(limits)` first thing in `main`, before it reads a byte of its request and before it starts any thread. A failure is fatal: the worker exits without reading, and the host treats that as a crash. There is no run without the barrier.

`enter` does, in order:

1. On Linux, checks that the process has exactly one thread. A seccomp filter set with `prctl` applies to the calling thread and to threads it starts later, not to threads already running, so a thread started earlier would be outside the barrier.
2. Closes every descriptor above stderr, whatever its number (`close_range` on Linux, the system's list of open descriptors on macOS), then checks that none is left.
3. Sets resource limits: no core file, no file writes (`RLIMIT_FSIZE` 0), three descriptors, the caller's CPU time, and on Linux the caller's address space. On macOS, which does not enforce an address-space limit, the host checks the peak resident size instead, as in the spike.
4. Enters the platform barrier:
   - **Linux:** `no_new_privs`, then a seccomp filter that checks the architecture and allows only what a runtime and its threads need: read and write on the descriptors it has, memory mapping, futexes, signal masks and handlers for itself, clocks and sleeping, random bytes, thread start-up calls and exit. Everything else kills the process (`SIGSYS`): no open, socket, exec or `ptrace`, and no signal to another process. `clone` is allowed only with `CLONE_THREAD`, so a thread can start and a process cannot. `clone3` is answered with `ENOSYS`, because its flags are in memory the filter cannot read; the C library then falls back to `clone`.
   - **macOS:** a Seatbelt profile that denies by default, with sandbox profile hardening on top. Process creation, files, the network and IPC are denied. Seatbelt applies to the whole process, threads included.

The caller chooses the CPU and memory limits (`Limits`). `Limits::RUN` is the spike's fixed values for one script run (1 s of CPU, 64 MiB). A session that lives for an interface ([host API](host-api.md)) needs a different CPU budget, which the host sets.

## Threads, and why the decoder differs

The decoder allows no thread. A script worker needs one: the Luau worker's watchdog ends a script that the interpreter's own interrupt cannot reach ([sandbox limits](sandbox-limits.md)). The barrier therefore allows threads and refuses processes. On Linux it does not set `RLIMIT_NPROC`, which counts threads there; process creation is stopped by the filter. On macOS the process limit counts processes only and stays at zero.

## What the host does

`host::command(worker, scratch)` builds the command that starts a worker: an empty environment, an empty scratch directory as its working directory, its own process group, and piped stdin, stdout and stderr. The rest of the host side (reading at most the reply cap, validating, killing the group) is as in the design record.

## Tests

`tests/barrier.rs` runs a stand-in worker, `lumen-script-hostile`, which runs no script. It plays a runtime that has already failed to deny something and tries the forbidden thing itself. Each case runs once with no barrier (the control, which must reach the thing, so the test can fail) and once inside it, with the platform barrier alone and with the full entry. The cases:

| Case | Inside the barrier |
|---|---|
| Read a file the test wrote | refused |
| Write a file | refused, and no file is left |
| Connect to a listener on localhost | refused |
| Start a program | refused |
| Fork, and on Linux a raw `clone3` | refused |
| Write to a descriptor inherited at a high number | fails: it was closed |
| A probe of the sandbox profile hardening | refused |
| The worker's own environment | empty, from the host's command |
| Start a thread and join it | works |
| Spin with no budget of its own | stopped by the CPU limit (`SIGXCPU`) |
| On Linux, enter after starting a thread | refused, exit 70 |

On Linux a refusal is death by `SIGSYS` with nothing written. On macOS the call fails and the stand-in reports it. Anything else, such as a crash for another reason, fails the test. Mutating the filter (allowing every `clone`, allowing `clone3`, allowing `openat`) fails the matching tests on Linux.

The tests run in CI on Linux and macOS. They were also run in a fresh local Ubuntu 24.04 aarch64 virtual machine, deleted afterwards.

## Not here

Windows, which is later work: `enter` returns an error there, so no worker can run. The host API, permissions, and starting the real worker from Bright.

## Merging

Adding this crate changes `Cargo.lock` (one first-party entry; `libc` is already locked). It merges with or after the first change that brings the runtime into the lock file, under that change's evidence, as [the supply-chain review](../plans/lua-supply-chain-review.md) requires.
