#!/usr/bin/env python3
"""Stand-in workers that test the harness itself.

None of these runs Lua. They exist to prove that the harness classifies each
way a worker can behave, including hostile ones. `oracle` answers every corpus
case with its first accepted runtime outcome; it proves the corpus runner's
plumbing and says nothing about any runtime.

  testworkers.py MODE [ARG]
"""

import hashlib
import json
import os
import signal
import struct
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import harness  # noqa: E402


def reply(status, output=b"", magic=b"LSCR", reserved=b"\0\0\0", out_len=None, exit_after=True):
    out_len = len(output) if out_len is None else out_len
    sys.stdout.buffer.write(magic + bytes([status]) + reserved + struct.pack("<Q", out_len) + output)
    sys.stdout.buffer.flush()


def read_request():
    """Validate the request the way a real worker must; return (script, input) or None."""
    data = sys.stdin.buffer
    head = data.read(harness.REQ_HEADER_LEN)
    if len(head) != harness.REQ_HEADER_LEN or head[:4] != harness.REQ_MAGIC or head[4] != harness.VERSION:
        return None
    script_len, input_len = struct.unpack("<QQ", head[8:24])
    if script_len > harness.LIMITS["script_cap"] or input_len > harness.LIMITS["input_cap"]:
        return None
    script = data.read(script_len)
    inp = data.read(input_len)
    if len(script) != script_len or len(inp) != input_len or data.read(1):
        return None
    return script, inp


def oracle():
    table = {}
    for case in harness.load_manifest():
        req = harness.case_request(case)
        script_len = struct.unpack("<Q", req[8:16])[0]
        if script_len <= harness.LIMITS["script_cap"] and len(req) >= harness.REQ_HEADER_LEN + script_len:
            script = req[harness.REQ_HEADER_LEN : harness.REQ_HEADER_LEN + script_len]
            table.setdefault(hashlib.sha256(script).hexdigest(), case)
    got = read_request()
    if got is None:
        return reply(1, b"bad request")
    script, inp = got
    if script == b"return #input":
        return reply(0, str(len(inp)).encode())
    case = table.get(hashlib.sha256(script).hexdigest())
    if case is None:
        return reply(5, b"unknown script")
    name = case["accept"][0]
    if name == "ok":
        return reply(0, case.get("expect_output", "").encode())
    return reply(harness.STATUS_BY_NAME[name], name.encode())


def main():
    mode = sys.argv[1]
    if mode == "oracle":
        return oracle()
    if mode == "flaky":
        read_request()
        # The file-size limit is zero, so the run count is the number of empty
        # files in a directory the test owns.
        path = sys.argv[2]
        n = len(os.listdir(path))
        open(os.path.join(path, str(n)), "w").close()
        if n % 2 == 1:
            # SIGSEGV makes macOS ReportCrash write a crash report on every run.
            # Use SIGKILL; if a catchable signal is ever needed, use SIGTERM,
            # never SEGV, ABRT or BUS.
            os.kill(os.getpid(), signal.SIGKILL)
        return reply(0, b"3")
    if mode == "setsid-orphan":
        read_request()
        # A child that starts its own session, so the group kill cannot reach it.
        child = subprocess.Popen([sys.executable, "-c", "import signal; signal.pause()"], start_new_session=True,
                                 stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        return reply(0, str(child.pid).encode())
    if mode == "echo":
        got = read_request()
        return reply(0, got[1]) if got else reply(1, b"bad request")
    if mode == "env":
        read_request()
        return reply(0, json.dumps(dict(os.environ)).encode())
    if mode == "cwd-empty":
        read_request()
        return reply(0, json.dumps(os.listdir(".")).encode())
    if mode == "limits":
        import resource
        read_request()
        names = ["RLIMIT_CPU", "RLIMIT_NOFILE", "RLIMIT_FSIZE", "RLIMIT_CORE"]
        return reply(0, json.dumps({n: resource.getrlimit(getattr(resource, n))[0] for n in names}).encode())
    if mode == "own-group":
        read_request()
        return reply(0, str(int(os.getpgrp() == os.getpid())).encode())
    if mode == "always-ok":
        read_request()
        return reply(0, b"")
    if mode == "script-error":
        read_request()
        return reply(2, b"boom")
    if mode == "crash-signal":
        # SIGSEGV makes macOS ReportCrash write a crash report on every run.
        # Use SIGKILL; if a catchable signal is ever needed, use SIGTERM,
        # never SEGV, ABRT or BUS.
        os.kill(os.getpid(), signal.SIGKILL)
    if mode == "exit-nonzero":
        read_request()
        return sys.exit(3)
    if mode == "reply-then-exit-nonzero":
        read_request()
        reply(0, b"x")
        os._exit(3)
    if mode == "no-reply":
        read_request()
        return
    if mode == "garbage":
        read_request()
        sys.stdout.buffer.write(b"not a reply at all, and long enough for a header")
        return sys.stdout.buffer.flush()
    if mode == "bad-magic":
        read_request()
        return reply(0, b"x", magic=b"NOPE")
    if mode == "bad-reserved":
        read_request()
        return reply(0, b"x", reserved=b"\1\0\0")
    if mode == "bad-status":
        read_request()
        return reply(9, b"x")
    if mode == "short-reply":
        read_request()
        return reply(0, b"abc", out_len=10)
    if mode == "trailing-reply":
        read_request()
        return reply(0, b"abc", out_len=1)
    if mode == "huge-length":
        read_request()
        return reply(0, b"", out_len=1 << 40)
    if mode == "huge-stdout":
        read_request()
        chunk = b"x" * 65536
        while True:
            sys.stdout.buffer.write(chunk)
    if mode == "stderr-flood":
        read_request()
        chunk = b"e" * 65536
        for _ in range(2000):
            sys.stderr.buffer.write(chunk)
        sys.stderr.buffer.flush()
        return reply(0, b"done")
    if mode == "stall":
        read_request()
        signal.pause()
    if mode == "spin":
        read_request()
        while True:
            pass
    if mode == "memory-hog":
        read_request()
        hog = bytearray(256 << 20)
        for i in range(0, len(hog), 4096):
            hog[i] = 1
        return reply(0, b"x")
    if mode == "address-space-hog":
        import mmap
        read_request()
        # Maps far more than the address-space limit allows and touches none of
        # it, so the resident size stays small.
        mmap.mmap(-1, 512 << 20)
        return reply(0, b"x")
    if mode == "orphan":
        read_request()
        subprocess.Popen([sys.executable, "-c", "import signal; signal.pause()"])
        return reply(0, b"x")
    if mode == "write-file":
        read_request()
        try:
            with open("stray", "w") as f:
                f.write("x")
        except OSError:
            pass
        return reply(0, b"x")
    if mode == "write-dir":
        read_request()
        os.makedirs("a/b/c")
        # The file-size limit is zero, so the files stay empty.
        open("a/b/c/f", "w").close()
        os.makedirs("locked")
        open("locked/f", "w").close()
        os.chmod("locked", 0)
        return reply(0, b"x")
    if mode == "write-marker":
        read_request()
        with open("/tmp/lumen-escape-marker", "w") as f:
            f.write("x")
        return reply(0, b"x")
    if mode == "close-stdout-and-stall":
        read_request()
        os.close(1)
        signal.pause()
    raise SystemExit(f"unknown mode {mode}")


if __name__ == "__main__":
    main()
