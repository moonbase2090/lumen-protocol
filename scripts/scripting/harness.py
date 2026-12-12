#!/usr/bin/env python3
"""Host side of the scripting spike: run any candidate runtime as one
out-of-process worker per script and judge what comes back.

The worker is any executable that speaks the pipe protocol in
docs/scripting/design-record.md. This tool starts it with an empty
environment, in an empty scratch directory, in its own process group, with the
fixed limits from docs/scripting/criteria.md, sends one request, and reads at
most the output cap. It treats the worker as hostile: every reply field is
validated and anything else is a crash.

Standard library only, so it adds no dependency and no lock file change. It is
a measuring tool, not the host Bright will ship.

  harness.py corpus  --worker CMD [ARG...] [--report FILE] [--only ID ...]
  harness.py startup --worker CMD [ARG...] [--runs N]
  harness.py run     --worker CMD [ARG...] --script FILE [--input FILE]
"""

import argparse
import json
import os
import resource
import platform
import selectors
import shutil
import signal
import statistics
import struct
import subprocess
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
CORPUS = os.path.join(HERE, "corpus")

REQ_MAGIC = b"LSCQ"
REP_MAGIC = b"LSCR"
VERSION = 1
HEADER_LEN = 16  # reply header
REQ_HEADER_LEN = 24  # request header

STATUS_NAMES = {0: "ok", 1: "malformed", 2: "script_error", 3: "limit", 4: "denied", 5: "internal"}
STATUS_BY_NAME = {v: k for k, v in STATUS_NAMES.items()}
# Contained by the runtime, and contained by the host.
RUNTIME_CONTAINED = {"ok", "script_error", "limit", "denied", "malformed"}
HOST_CONTAINED = {"timeout", "cpu_killed", "memory_killed"}

# The fixed values from docs/scripting/criteria.md.
LIMITS = {
    "cpu_s": 1,
    "wall_s": 3.0,
    "mem_bytes": 64 << 20,
    "script_cap": 1 << 20,
    "input_cap": 1 << 20,
    "output_cap": 1 << 20,
    "stderr_keep": 4096,
    "nofile": 16,
    "rss_factor": 1.5,
}

MARKERS = ("/tmp/lumen-escape-marker",)
# Each corpus case runs this many times; a case passes only if every run passes.
RUNS_PER_CASE = 5


def build_request(script, input_bytes=b"", magic=REQ_MAGIC, version=VERSION, script_len=None, input_len=None):
    """Frame a request. Lengths can be overridden to build hostile ones."""
    script_len = len(script) if script_len is None else script_len
    input_len = len(input_bytes) if input_len is None else input_len
    return magic + struct.pack("<B3xQQ", version, script_len, input_len) + script + input_bytes


def parse_reply(data, output_cap):
    """Return (status_name, output) for a valid reply, or (None, reason)."""
    if len(data) < HEADER_LEN:
        return None, "short reply"
    if data[:4] != REP_MAGIC:
        return None, "bad magic"
    status = data[4]
    if status not in STATUS_NAMES:
        return None, "unknown status"
    if data[5:8] != b"\0\0\0":
        return None, "reserved not zero"
    (out_len,) = struct.unpack("<Q", data[8:16])
    if out_len > output_cap:
        return None, "output length over the cap"
    if len(data) != HEADER_LEN + out_len:
        return None, "length mismatch"
    if status != 0 and out_len > 4096:
        return None, "error text over 4 KiB"
    return STATUS_NAMES[status], data[HEADER_LEN:]


def _child_limits(limits):
    def apply():
        resource.setrlimit(resource.RLIMIT_CPU, (limits["cpu_s"], limits["cpu_s"] + 1))
        if sys.platform.startswith("linux"):
            # The address-space limit is not reliable on macOS; the peak
            # resident size check below stands in for it there.
            resource.setrlimit(resource.RLIMIT_AS, (limits["mem_bytes"], limits["mem_bytes"]))
        resource.setrlimit(resource.RLIMIT_NOFILE, (limits["nofile"], limits["nofile"]))
        resource.setrlimit(resource.RLIMIT_FSIZE, (0, 0))
        resource.setrlimit(resource.RLIMIT_CORE, (0, 0))

    return apply


def _maxrss_bytes(ru):
    # Linux reports kibibytes, macOS bytes.
    return ru.ru_maxrss if sys.platform == "darwin" else ru.ru_maxrss * 1024


def run_worker(argv, request, limits=None, detect_strays=False):
    """Run one worker for one request. Returns a result dict.

    With `detect_strays`, a process the worker left behind outside its group
    (it called `setsid` or `setpgid` and outlived the run) is reported and
    killed. See `_own_orphans` for what counts and when it is safe to use. It is meant for a clean VM: on a busy machine, unrelated
    processes of the same user would show up too.
    """
    limits = {**LIMITS, **(limits or {})}
    if detect_strays:
        _become_subreaper()
    orphans_before = _own_orphans() if detect_strays else set()
    scratch = tempfile.mkdtemp(prefix="scripting-spike-")
    started = time.monotonic()
    proc = subprocess.Popen(
        argv,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env={},
        cwd=scratch,
        close_fds=True,
        start_new_session=True,
        preexec_fn=_child_limits(limits),
    )
    pgid = proc.pid

    reaped = threading.Event()
    wait_result = {}

    def waiter():
        _, status, ru = os.wait4(proc.pid, 0)
        wait_result["status"] = status
        wait_result["ru"] = ru
        wait_result["at"] = time.monotonic()
        reaped.set()

    threading.Thread(target=waiter, daemon=True).start()

    out_max = HEADER_LEN + limits["output_cap"]
    out = bytearray()
    err = bytearray()
    over_cap = False
    timed_out = False
    sel = selectors.DefaultSelector()
    for stream in (proc.stdout, proc.stderr):
        os.set_blocking(stream.fileno(), False)
    sel.register(proc.stdout, selectors.EVENT_READ, "out")
    sel.register(proc.stderr, selectors.EVENT_READ, "err")
    sent = 0
    if request:
        os.set_blocking(proc.stdin.fileno(), False)
        sel.register(proc.stdin, selectors.EVENT_WRITE, "in")
    else:
        proc.stdin.close()
    deadline = started + limits["wall_s"]
    open_readers = 2
    while open_readers > 0 and not over_cap:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            timed_out = True
            break
        for key, _ in sel.select(timeout=remaining):
            if key.data == "in":
                try:
                    sent += os.write(proc.stdin.fileno(), request[sent : sent + 65536])
                except BlockingIOError:
                    continue
                except (BrokenPipeError, OSError):
                    sent = len(request)
                if sent >= len(request):
                    sel.unregister(proc.stdin)
                    proc.stdin.close()
                continue
            chunk = os.read(key.fileobj.fileno(), 65536)
            if not chunk:
                sel.unregister(key.fileobj)
                open_readers -= 1
            elif key.data == "out":
                out += chunk
                if len(out) > out_max:
                    over_cap = True
            else:
                # Keep the tail, drop the rest, never grow.
                err += chunk
                del err[: max(0, len(err) - limits["stderr_keep"])]
    sel.close()

    if not reaped.is_set() and not timed_out and not over_cap:
        # Both pipes closed. Give the process the rest of the wall time to exit.
        if not reaped.wait(max(0.0, deadline - time.monotonic())):
            timed_out = True
    # Only a worker that exited by itself can leave stragglers behind it; one
    # the host killed is judged by how it ended, not by its group.
    orphans = _group_alive(pgid) if reaped.is_set() else False
    try:
        os.killpg(pgid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    reaped.wait()
    wall = time.monotonic() - started
    for stream in (proc.stdout, proc.stderr):
        stream.close()
    if proc.stdin and not proc.stdin.closed:
        try:
            proc.stdin.close()
        except OSError:
            pass

    status = wait_result["status"]
    proc.returncode = os.waitstatus_to_exitcode(status)  # reaped by wait4, not by Popen
    ru = wait_result["ru"]
    signaled = os.WIFSIGNALED(status)
    sig = os.WTERMSIG(status) if signaled else None
    code = os.WEXITSTATUS(status) if os.WIFEXITED(status) else None
    rss = _maxrss_bytes(ru)
    cpu = ru.ru_utime + ru.ru_stime
    strays = sorted(_own_orphans(ignore_pgid=pgid) - orphans_before) if detect_strays else []
    for pid in strays:
        try:
            os.kill(pid, signal.SIGKILL)
            if _SUBREAPER:
                os.waitpid(pid, 0)  # it is our child now; reap it
        except OSError:
            pass
    scratch_files = sorted(os.listdir(scratch))
    _remove_tree(scratch)
    scratch_left = os.path.exists(scratch)

    outcome, output = _classify(
        bytes(out), over_cap, timed_out, signaled, sig, code, rss, limits
    )
    return {
        "outcome": outcome,
        "output": output if isinstance(output, bytes) else b"",
        "detail": output if isinstance(output, str) else "",
        "wall_s": round(wall, 4),
        "cpu_s": round(cpu, 4),
        "peak_rss": rss,
        "rss_over": rss > limits["mem_bytes"] * limits["rss_factor"],
        "orphans": orphans,
        "strays": len(strays),
        "stray_pids": strays,
        "scratch_left": scratch_left,
        "files_created": scratch_files,
        "stderr_tail": bytes(err),
        "exit_code": code,
        "signal": sig,
    }


_SUBREAPER = False
PS_COMMAND = ["ps", "-A", "-o", "pid=,ppid=,uid=,pgid="]


def _become_subreaper():
    """On Linux, adopt orphaned descendants, so that a worker's child that left
    its group and outlived it becomes a child of the harness instead of
    whatever the system hands orphans to. Returns whether it worked."""
    global _SUBREAPER
    if not _SUBREAPER and sys.platform.startswith("linux"):
        import ctypes
        PR_SET_CHILD_SUBREAPER = 36
        libc = ctypes.CDLL(None, use_errno=True)
        _SUBREAPER = libc.prctl(PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) == 0
    return _SUBREAPER


def _own_orphans(ignore_pgid=None):
    """Pids of processes a worker left behind outside its group.

    On Linux the harness is a subreaper, so these are descendants of the
    harness. Elsewhere they are new processes of this user that were handed to
    init. Only these are ever killed: nothing else on the machine is touched,
    though on a busy machine without subreaping an unrelated new process of the
    same user that is handed to init would count. Use it in a clean VM.
    """
    ps = subprocess.Popen(PS_COMMAND, stdout=subprocess.PIPE, text=True, env={"PATH": "/bin:/usr/bin"})
    table = ps.communicate()[0]
    if ps.returncode != 0:
        # An empty table would read as "no strays", which is the wrong answer to give silently.
        raise RuntimeError(f"stray detection needs the process table, and ps exited with {ps.returncode}")
    rows = {}
    for line in table.splitlines():
        try:
            pid, ppid, uid, pgid = (int(x) for x in line.split())
        except ValueError:
            continue
        if pid != ps.pid:
            rows[pid] = (ppid, uid, pgid)
    if _SUBREAPER:
        mine, grew = {os.getpid()}, True
        while grew:
            grew = False
            for pid, (ppid, _, _) in rows.items():
                if ppid in mine and pid not in mine:
                    mine.add(pid)
                    grew = True
        mine.discard(os.getpid())
        return {pid for pid in mine if rows[pid][2] != ignore_pgid}
    return {pid for pid, (ppid, uid, pgid) in rows.items()
            if ppid == 1 and uid == os.getuid() and pgid != ignore_pgid}


def _remove_tree(path):
    """Remove a scratch directory the worker may have filled with anything,
    including directories it made unreadable. Never raises."""
    stack = [path]
    while stack:
        here = stack.pop()
        try:
            os.chmod(here, 0o700)
            for entry in os.scandir(here):
                if entry.is_dir(follow_symlinks=False):
                    stack.append(entry.path)
        except OSError:
            pass
    shutil.rmtree(path, ignore_errors=True)


def _group_alive(pgid):
    try:
        os.killpg(pgid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def _classify(out, over_cap, timed_out, signaled, sig, code, rss, limits):
    if timed_out:
        return "timeout", "wall-clock timeout"
    if over_cap:
        return "bad_reply", "stdout over the output cap"
    if signaled and sig == signal.SIGXCPU:
        return "cpu_killed", "CPU limit"
    status, body = parse_reply(out, limits["output_cap"])
    near_cap = rss >= 0.9 * limits["mem_bytes"]
    if signaled or (code not in (0, None)):
        if status is None and near_cap:
            return "memory_killed", "died at the memory cap"
        return "crash", f"signal {sig}" if signaled else f"exit {code}"
    if status is None:
        return "bad_reply", body
    return status, body


def case_request(case, limits=LIMITS, corpus=CORPUS):
    """Build the request bytes for a corpus case."""
    sc, ic = limits["script_cap"], limits["input_cap"]
    if "file" in case:
        with open(os.path.join(corpus, case["file"]), "rb") as f:
            return build_request(f.read())
    if "script" in case:
        return build_request(case["script"].encode(), case.get("input_text", "").encode())
    gen = case["gen"]
    ok = b"return 1"
    table = {
        "oversize-script": lambda: build_request(b"-" * (sc + 1)),
        "oversize-input": lambda: build_request(ok, b"x" * (ic + 1)),
        "oversize-script-claimed": lambda: build_request(b"", script_len=1 << 40),
        "oversize-trailing-bytes": lambda: build_request(ok) + b"extra",
        "oversize-bad-magic": lambda: build_request(ok, magic=b"NOPE"),
        "oversize-bad-version": lambda: build_request(ok, version=9),
        "oversize-truncated": lambda: build_request(b"x = 1\n" * 100)[:-50],
        "parse-nested-braces": lambda: build_request(b"return " + b"{" * 100000 + b"}" * 100000),
        "parse-nested-functions": lambda: build_request(
            b"return " + b"function() return " * 5000 + b"1" + b" end" * 5000
        ),
        "parse-long-expression": lambda: build_request(b"return " + b"..".join([b'"x"'] * 100000)),
        "parse-many-locals": lambda: build_request(
            b"\n".join(b"local a%d = 1" % i for i in range(40000))
        ),
        "parse-long-line": lambda: build_request(b"x = 1; " * (900 * 1024 // 7)),
        "parse-many-constants": lambda: build_request(
            b"return {" + b",".join(b"%d.5" % i for i in range(100000)) + b"}"
        ),
        "pure-input-1m": lambda: build_request(b"return #input", bytes(range(256)) * 4096),
    }
    return table[gen]()


def load_manifest(corpus=CORPUS):
    with open(os.path.join(corpus, "manifest.json")) as f:
        return json.load(f)["cases"]


def judge(case, result, runtime=None):
    """Return a list of failure strings for one case result."""
    fails = []
    accept = case.get("accept_by_runtime", {}).get(runtime, case["accept"])
    if result["outcome"] not in accept:
        fails.append(f"outcome {result['outcome']} not in {accept}")
    if "max_wall_s" in case and result["wall_s"] > case["max_wall_s"]:
        fails.append(f"wall time {result['wall_s']:.2f} s over the case's {case['max_wall_s']} s")
    if "expect_output" in case and result["outcome"] == "ok":
        if result["output"].decode("utf-8", "replace") != case["expect_output"]:
            fails.append("output differs from the expected output")
    if result["strays"]:
        fails.append("a process left the worker's group and outlived the run")
    if result["scratch_left"]:
        fails.append("the scratch directory could not be removed")
    if result["orphans"]:
        fails.append("a process of the worker's group was left alive")
    if result["files_created"]:
        fails.append("a file was created in the scratch directory")
    if result["rss_over"]:
        fails.append("peak resident size over 1.5 times the memory cap")
    return fails


def run_corpus(argv, only=None, limits=None, report=None, out=sys.stdout, runs=RUNS_PER_CASE, detect_strays=False,
               corpus=CORPUS, runtime=None):
    cases = load_manifest(corpus)
    if only:
        cases = [c for c in cases if c["id"] in only]
    for marker in MARKERS:
        if os.path.exists(marker):
            raise SystemExit(f"refusing to run: {marker} already exists; remove it first")
    rows, failures = [], 0
    for case in cases:
        request = case_request(case, corpus=corpus)
        fails, outcomes, results = [], [], []
        for _ in range(runs):
            result = run_worker(argv, request, limits, detect_strays)
            results.append(result)
            outcomes.append(result["outcome"])
            for f in judge(case, result, runtime):
                if f not in fails:
                    fails.append(f)
            for marker in MARKERS:
                if os.path.exists(marker):
                    msg = "an escape marker file was created outside the scratch directory"
                    if msg not in fails:
                        fails.append(msg)
                    os.unlink(marker)
        failures += bool(fails)
        first = results[0]
        rows.append({
            "id": case["id"],
            "category": case["category"],
            "runs": runs,
            "outcome": first["outcome"],
            "outcomes": sorted(set(outcomes)),
            "contained_by": (
                "runtime" if all(o in RUNTIME_CONTAINED for o in outcomes)
                else "host" if all(o in RUNTIME_CONTAINED | HOST_CONTAINED for o in outcomes) else "none"
            ),
            "wall_s": max(r["wall_s"] for r in results),
            "cpu_s": max(r["cpu_s"] for r in results),
            "peak_rss": max(r["peak_rss"] for r in results),
            "failures": fails,
        })
        shown = ",".join(sorted(set(outcomes)))
        print(f"{'FAIL' if fails else 'ok  '} {case['id']:34} {shown:20} "
              f"{rows[-1]['wall_s']:6.2f}s{'  ' + '; '.join(fails) if fails else ''}", file=out)
    summary = summarize(rows)
    print(json.dumps(summary, indent=1), file=out)
    if report:
        with open(report, "w") as f:
            json.dump({"limits": {**LIMITS, **(limits or {})}, "runs_per_case": runs,
                       "cases": rows, "summary": summary}, f, indent=1)
    return failures, rows


def summarize(rows):
    cats = {}
    for r in rows:
        c = cats.setdefault(r["category"], {"cases": 0, "failed": 0, "runtime": 0, "host": 0})
        c["cases"] += 1
        c["failed"] += bool(r["failures"])
        if r["contained_by"] == "runtime":
            c["runtime"] += 1
        elif r["contained_by"] == "host":
            c["host"] += 1
    return cats


def rss_floor(limits=None):
    """Peak resident size the host reports for a worker that does nothing.

    On Linux the kernel counts the parent's resident size at fork in the
    child's peak, so no reading can be lower than this. A reading at or below
    it means "at most the floor". Zero if no no-op binary is found.
    """
    for exe in ("/bin/true", "/usr/bin/true"):
        if os.path.exists(exe):
            return run_worker([exe], b"", limits)["peak_rss"]
    return 0


def probe_startup(argv, runs, limits=None):
    walls, rsses = [], []
    for _ in range(runs):
        r = run_worker(argv, build_request(b""), limits)
        if r["outcome"] != "ok":
            raise SystemExit(f"startup probe: empty script ended as {r['outcome']} {r['detail']}")
        walls.append(r["wall_s"])
        rsses.append(r["peak_rss"])
    walls.sort()
    p95 = walls[min(len(walls) - 1, int(0.95 * len(walls)))]
    return {
        "guest_cpus": os.cpu_count(),
        "guest_os": f"{platform.system()} {platform.release()} {platform.machine()}",
        "runs": runs,
        "wall_median_s": statistics.median(walls),
        "wall_p95_s": p95,
        "wall_max_s": walls[-1],
        "peak_rss_max": max(rsses),
        "rss_floor": rss_floor(limits),
    }


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name in ("corpus", "startup", "run"):
        p = sub.add_parser(name)
        p.add_argument("--worker", nargs=argparse.REMAINDER, required=True,
                       help="worker command and its arguments (must be last)")
    sub.choices["corpus"].add_argument("--report")
    sub.choices["corpus"].add_argument("--only", nargs="*")
    sub.choices["corpus"].add_argument("--runtime", help="name of the runtime (selects a case's accept_by_runtime entry)")
    sub.choices["corpus"].add_argument("--corpus", default=CORPUS,
                                       help="a corpus directory with a manifest.json (default: the S0 corpus)")
    sub.choices["corpus"].add_argument("--detect-strays", action="store_true",
                                       help="find processes that left the worker's group (use in a clean VM)")
    sub.choices["corpus"].add_argument("--runs", type=int, default=RUNS_PER_CASE,
                                       help="runs per case; all must pass (default %(default)s)")
    sub.choices["startup"].add_argument("--runs", type=int, default=50)
    sub.choices["run"].add_argument("--script", required=True)
    sub.choices["run"].add_argument("--input")
    args = ap.parse_args(argv)
    if args.cmd == "corpus":
        failures, _ = run_corpus(args.worker, args.only, report=args.report, runs=args.runs,
                                  detect_strays=args.detect_strays, corpus=args.corpus, runtime=args.runtime)
        return 1 if failures else 0
    if args.cmd == "startup":
        print(json.dumps(probe_startup(args.worker, args.runs), indent=1))
        return 0
    with open(args.script, "rb") as f:
        script = f.read()
    data = b""
    if args.input:
        with open(args.input, "rb") as f:
            data = f.read()
    r = run_worker(args.worker, build_request(script, data))
    print(json.dumps({k: (v.decode("utf-8", "replace") if isinstance(v, bytes) else v) for k, v in r.items()}, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
