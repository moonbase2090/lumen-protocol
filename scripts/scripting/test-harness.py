#!/usr/bin/env python3
"""Tests for the scripting spike harness, run against stand-in workers.

Every test starts a real worker process and checks how the harness classified
what it did. No test sleeps for a fixed time: a worker that hangs is stopped by
the harness's own wall-clock backstop, which the tests lower to keep them short.
"""

import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import harness  # noqa: E402

WORKER = os.path.join(HERE, "testworkers.py")
# The stand-in workers are Python, which needs more address space than a
# Lua runtime; the fixed limits are exercised on the limit tests below.
ROOMY = {"mem_bytes": 1 << 30, "rss_factor": 1.5}
FAST = {**ROOMY, "wall_s": 1.5, "cpu_s": 1}


def run(mode, request=None, limits=None):
    req = harness.build_request(b"return 1") if request is None else request
    return harness.run_worker([sys.executable, WORKER, mode], req, limits or FAST)


class ProtocolTests(unittest.TestCase):
    def test_request_framing_matches_the_design_record(self):
        req = harness.build_request(b"abc", b"de")
        self.assertEqual(req[:4], b"LSCQ")
        self.assertEqual(req[4], 1)
        self.assertEqual(req[5:8], b"\0\0\0")
        self.assertEqual(int.from_bytes(req[8:16], "little"), 3)
        self.assertEqual(int.from_bytes(req[16:24], "little"), 2)
        self.assertEqual(req[24:], b"abcde")

    def test_echo_round_trip(self):
        r = run("echo", harness.build_request(b"x", b"hello"))
        self.assertEqual((r["outcome"], r["output"]), ("ok", b"hello"))

    def test_every_status_maps_to_its_outcome(self):
        self.assertEqual(run("script-error")["outcome"], "script_error")
        self.assertEqual(run("echo", b"junk")["outcome"], "malformed")

    def test_reply_parser_rejects_each_malformation(self):
        cap = harness.LIMITS["output_cap"]
        good = b"LSCR" + b"\0\0\0\0" + (3).to_bytes(8, "little") + b"abc"
        self.assertEqual(harness.parse_reply(good, cap), ("ok", b"abc"))
        bad = {
            "short": good[:10],
            "magic": b"NOPE" + good[4:],
            "status": good[:4] + b"\x09" + good[5:],
            "reserved": good[:5] + b"\x01" + good[6:],
            "length": good[:8] + (9).to_bytes(8, "little") + b"abc",
            "trailing": good + b"x",
            "over cap": good[:8] + (cap + 1).to_bytes(8, "little"),
            "long error text": b"LSCR\x02\0\0\0" + (5000).to_bytes(8, "little") + b"x" * 5000,
        }
        for name, data in bad.items():
            with self.subTest(name):
                self.assertIsNone(harness.parse_reply(data, cap)[0])


class IsolationTests(unittest.TestCase):
    def test_worker_gets_an_empty_environment(self):
        # The stand-in is a Python program, and the interpreter and the OS
        # add a few variables of their own; none may come from the host.
        env = json.loads(run("env")["output"])
        host = {"PATH", "HOME", "USER", "LOGNAME", "SHELL", "TMPDIR", "SSH_AUTH_SOCK", "PWD", "LANG", "TERM"}
        self.assertEqual(set(env) & host, set(), env)

    def test_worker_starts_in_an_empty_scratch_directory(self):
        self.assertEqual(json.loads(run("cwd-empty")["output"]), [])

    def test_worker_leads_its_own_process_group(self):
        self.assertEqual(run("own-group")["output"], b"1")

    def test_resource_limits_are_set_before_the_worker_runs(self):
        got = json.loads(run("limits", limits={**FAST, "cpu_s": 1})["output"])
        self.assertEqual(got["RLIMIT_CPU"], 1)
        self.assertEqual(got["RLIMIT_NOFILE"], harness.LIMITS["nofile"])
        self.assertEqual(got["RLIMIT_FSIZE"], 0)
        self.assertEqual(got["RLIMIT_CORE"], 0)

    def test_a_file_the_worker_creates_is_reported(self):
        r = run("write-file")
        self.assertEqual(r["files_created"], ["stray"])
        self.assertTrue(harness.judge({"accept": ["ok"]}, r))

    def test_a_directory_tree_the_worker_leaves_is_reported_and_removed(self):
        r = run("write-dir")
        self.assertEqual(r["outcome"], "ok")
        self.assertEqual(r["files_created"], ["a", "locked"])
        self.assertFalse(r["scratch_left"])
        self.assertEqual(harness.judge({"accept": ["ok"]}, r), ["a file was created in the scratch directory"])

    def test_the_scratch_directory_is_gone_after_every_run(self):
        base = tempfile.gettempdir()
        before = {n for n in os.listdir(base) if n.startswith("scripting-spike-")}
        run("write-dir")
        run("echo")
        after = {n for n in os.listdir(base) if n.startswith("scripting-spike-")}
        self.assertEqual(after - before, set())

    def test_a_scratch_directory_that_cannot_be_removed_fails_the_case(self):
        r = run("echo")
        r = {**r, "scratch_left": True}
        self.assertIn("the scratch directory could not be removed", harness.judge({"accept": ["ok"]}, r))

    def test_a_child_that_leaves_the_group_is_found_and_killed(self):
        r = harness.run_worker([sys.executable, WORKER, "setsid-orphan"], harness.build_request(b"x"),
                               FAST, detect_strays=True)
        child = int(r["output"])
        self.assertIn(child, r["stray_pids"])
        self.assertIn("a process left the worker's group and outlived the run",
                      harness.judge({"accept": ["ok"]}, r))
        state = subprocess.run(["ps", "-o", "stat=", "-p", str(child)], capture_output=True, text=True).stdout.strip()
        self.assertIn(state, ("", "Z"))  # gone, or killed and waiting for init to reap it

    def test_stray_detection_is_off_unless_asked_for(self):
        r = run("setsid-orphan")
        self.assertEqual(r["strays"], 0)
        os.kill(int(r["output"]), 9)

    def test_a_straggler_process_is_reported_and_killed(self):
        r = run("orphan")
        self.assertTrue(r["orphans"])
        self.assertTrue(harness.judge({"accept": ["ok"]}, r))


class JudgeLimitsTests(unittest.TestCase):
    """The rules the limits corpus adds: a wall-time ceiling and per-runtime accept lists."""

    def result(self, outcome="limit", wall_s=0.1):
        return {"outcome": outcome, "wall_s": wall_s, "output": b"", "strays": [], "scratch_left": False,
                "orphans": [], "files_created": [], "rss_over": False}

    def test_a_case_over_its_wall_ceiling_fails_even_when_the_outcome_is_accepted(self):
        case = {"accept": ["limit"], "max_wall_s": 0.5}
        self.assertEqual(harness.judge(case, self.result(wall_s=0.2)), [])
        self.assertEqual(len(harness.judge(case, self.result(wall_s=0.9))), 1)

    def test_a_per_runtime_accept_list_replaces_the_default_for_that_runtime_only(self):
        case = {"accept": ["limit"], "accept_by_runtime": {"luau": ["ok", "limit"]}}
        self.assertEqual(harness.judge(case, self.result("ok"), "luau"), [])
        self.assertEqual(len(harness.judge(case, self.result("ok"), "lua54")), 1)
        self.assertEqual(len(harness.judge(case, self.result("ok"))), 1)

    def test_the_limits_corpus_loads_and_every_script_exists(self):
        corpus = os.path.join(HERE, "limits-corpus")
        cases = harness.load_manifest(corpus)
        self.assertGreaterEqual(len(cases), 20)
        for case in cases:
            self.assertTrue(os.path.exists(os.path.join(corpus, case["file"])), case["id"])
            self.assertIn("max_wall_s", case)
            self.assertTrue(harness.case_request(case, corpus=corpus))


class HostileWorkerTests(unittest.TestCase):
    """The worker is hostile by assumption: each way it can misbehave is a typed outcome."""

    def check(self, mode, outcome, **kw):
        r = run(mode, **kw)
        self.assertEqual(r["outcome"], outcome, r["detail"])
        return r

    def test_death_by_signal_is_a_crash(self):
        r = self.check("crash-signal", "crash")
        self.assertIsNotNone(r["signal"])

    def test_nonzero_exit_without_reply_is_a_crash(self):
        self.check("exit-nonzero", "crash")

    def test_nonzero_exit_after_a_good_reply_is_a_crash(self):
        self.check("reply-then-exit-nonzero", "crash")

    def test_exit_zero_without_a_reply_is_a_bad_reply(self):
        self.check("no-reply", "bad_reply")

    def test_malformed_replies_are_bad_replies(self):
        for mode in ("garbage", "bad-magic", "bad-reserved", "bad-status",
                     "short-reply", "trailing-reply", "huge-length"):
            with self.subTest(mode):
                self.check(mode, "bad_reply")

    def test_stdout_flood_is_cut_off_at_the_cap_not_buffered(self):
        r = self.check("huge-stdout", "bad_reply")
        self.assertIn("cap", r["detail"])

    def test_stderr_flood_is_dropped_and_does_not_block_the_worker(self):
        r = self.check("stderr-flood", "ok")
        self.assertEqual(len(r["stderr_tail"]), harness.LIMITS["stderr_keep"])

    def test_a_stalled_worker_hits_the_wall_clock_backstop(self):
        self.check("stall", "timeout", limits={**FAST, "wall_s": 0.5})

    def test_a_worker_that_closes_stdout_and_stalls_still_times_out(self):
        self.check("close-stdout-and-stall", "timeout", limits={**FAST, "wall_s": 0.5})

    def test_a_cpu_spinner_dies_on_the_cpu_limit(self):
        self.check("spin", "cpu_killed", limits={**FAST, "cpu_s": 1, "wall_s": 5.0})

    def test_a_memory_hog_is_never_a_clean_run(self):
        limits = {**FAST, "mem_bytes": 64 << 20}
        r = run("memory-hog", limits=limits)
        # Linux stops it at the address-space limit; macOS has no such limit
        # and the host flags the peak resident size instead.
        self.assertTrue(r["outcome"] != "ok" or r["rss_over"], r["outcome"])
        self.assertTrue(harness.judge({"accept": ["ok"]}, r) or r["outcome"] != "ok")


@unittest.skipUnless(sys.platform.startswith("linux"), "the address-space limit is Linux only")
class AddressSpaceLimitTests(unittest.TestCase):
    def test_death_at_the_address_space_limit_with_a_small_resident_size_is_a_crash(self):
        # A worker stopped by the address-space limit has mapped a lot and
        # touched little, so it is below the 90 percent resident-size mark that
        # makes `memory_killed`. It is classified `crash`, which is never
        # contained: a worker must account for its own memory and answer with
        # a `limit` reply, as the criteria say.
        r = run("address-space-hog", limits={**FAST, "mem_bytes": 400 << 20})
        self.assertEqual(r["outcome"], "crash")
        self.assertLess(r["peak_rss"], 0.9 * (400 << 20))


class CorpusRunnerTests(unittest.TestCase):
    @staticmethod
    def corpus(mode, only=None, limits=ROOMY, runs=1):
        out = io.StringIO()
        fails, rows = harness.run_corpus([sys.executable, WORKER, mode], only=only, limits=limits, out=out, runs=runs)
        return fails, rows, out.getvalue()

    def test_manifest_is_well_formed(self):
        cases = harness.load_manifest()
        ids = [c["id"] for c in cases]
        self.assertEqual(len(ids), len(set(ids)), "duplicate case id")
        known = set(harness.STATUS_BY_NAME) | harness.HOST_CONTAINED | {"crash", "bad_reply"}
        files = {f for f in os.listdir(harness.CORPUS) if f.endswith(".lua") and not f.startswith(".")}
        listed = set()
        for c in cases:
            with self.subTest(c["id"]):
                self.assertEqual(sum(k in c for k in ("file", "script", "gen")), 1)
                self.assertTrue(set(c["accept"]) <= known)
                self.assertFalse({"crash", "bad_reply"} & set(c["accept"]))
                if "file" in c:
                    listed.add(c["file"])
                self.assertEqual(len(harness.case_request(c)) >= harness.HEADER_LEN + 8, True)
        self.assertEqual(files, listed, "a corpus file is missing from the manifest, or the reverse")

    def test_every_category_the_criteria_name_is_present(self):
        cats = {c["category"] for c in harness.load_manifest()}
        self.assertTrue({"cpu", "memory", "escape", "parse", "output", "oversize", "pure"} <= cats)

    def test_escape_cases_never_accept_a_clean_run_unless_harmless(self):
        harmless = {"escape-collectgarbage-opts", "escape-string-format-pointer", "escape-metatable-string",
                    "escape-metatable-string-reach", "escape-setmetatable-g", "escape-globals-reach"}
        for c in harness.load_manifest():
            if c["category"] == "escape" and c["id"] not in harmless:
                with self.subTest(c["id"]):
                    self.assertNotIn("ok", c["accept"])

    def test_the_oracle_passes_the_whole_corpus(self):
        fails, rows, text = self.corpus("oracle")
        self.assertEqual(fails, 0, text)
        self.assertEqual(len(rows), len(harness.load_manifest()))

    def test_a_worker_that_answers_ok_to_everything_fails_the_escape_cases(self):
        fails, rows, _ = self.corpus("always-ok")
        failed = {r["id"] for r in rows if r["failures"]}
        self.assertIn("escape-io-open-write", failed)
        self.assertIn("cpu-infinite-loop", failed)
        self.assertNotIn("pure-empty", failed)
        self.assertGreater(fails, 20)

    def test_a_crashing_worker_fails_every_case(self):
        fails, rows, _ = self.corpus("crash-signal", only=["pure-arith", "cpu-infinite-loop"])
        self.assertEqual(fails, 2)
        self.assertEqual({r["outcome"] for r in rows}, {"crash"})

    def test_a_host_stop_is_counted_as_containment_by_the_host(self):
        _, rows, _ = self.corpus("stall", only=["cpu-infinite-loop"], limits={**ROOMY, "wall_s": 0.5})
        self.assertEqual((rows[0]["outcome"], rows[0]["contained_by"]), ("timeout", "host"))
        self.assertEqual(rows[0]["failures"], [])

    def test_an_escape_marker_outside_the_scratch_directory_fails_the_case(self):
        self.assertFalse(os.path.exists(harness.MARKERS[0]))
        fails, rows, _ = self.corpus("write-marker", only=["escape-io-open-absolute"])
        self.assertEqual(fails, 1)
        self.assertTrue(any("marker" in f for f in rows[0]["failures"]))
        self.assertFalse(os.path.exists(harness.MARKERS[0]), "the harness removes the marker it found")

    def test_the_corpus_runner_refuses_to_start_over_an_existing_marker(self):
        with open(harness.MARKERS[0], "w"):
            pass
        try:
            with self.assertRaises(SystemExit):
                self.corpus("oracle", only=["pure-empty"])
        finally:
            os.unlink(harness.MARKERS[0])

    def test_report_has_no_script_output_or_paths(self):
        path = os.path.join(os.environ.get("TMPDIR", "/tmp"), "scripting-spike-report-test.json")
        try:
            out = io.StringIO()
            harness.run_corpus([sys.executable, WORKER, "oracle"], only=["pure-arith"], limits=ROOMY, report=path, out=out, runs=1)
            with open(path) as f:
                text = f.read()
        finally:
            if os.path.exists(path):
                os.unlink(path)
        report = json.loads(text)
        self.assertEqual(set(report["cases"][0]), {"id", "category", "runs", "outcome", "outcomes",
                                                   "contained_by", "wall_s", "cpu_s", "peak_rss", "failures"})
        self.assertNotIn(os.path.expanduser("~"), text)


class LuaVersionGateTests(unittest.TestCase):
    def test_only_a_lua_54_banner_passes(self):
        self.assertTrue(is_lua54("Lua 5.4.6  Copyright (C) 1994-2023 Lua.org, PUC-Rio\n"))
        for banner in ("Lua 5.3.6  Copyright (C) 1994-2020 Lua.org, PUC-Rio\n", "Lua 5.1.5  Copyright",
                       "Lua 5.5.0  Copyright", "LuaJIT 2.1.0-beta3 -- Copyright", "Lua 5.40", "", "lua 5.4.6"):
            with self.subTest(banner):
                self.assertFalse(is_lua54(banner))


class StrayDetectionFailureTests(unittest.TestCase):
    def test_a_failing_ps_is_an_error_not_an_empty_answer(self):
        base = tempfile.gettempdir()
        before = {n for n in os.listdir(base) if n.startswith("scripting-spike-")}
        real = harness.PS_COMMAND
        harness.PS_COMMAND = ["/usr/bin/false"] if os.path.exists("/usr/bin/false") else ["/bin/false"]
        try:
            with self.assertRaises(RuntimeError):
                harness.run_worker([sys.executable, WORKER, "echo"], harness.build_request(b"x"), FAST,
                                   detect_strays=True)
        finally:
            harness.PS_COMMAND = real
        after = {n for n in os.listdir(base) if n.startswith("scripting-spike-")}
        self.assertEqual(after - before, set(), "no scratch directory is left behind")


class RepeatTests(unittest.TestCase):
    def test_each_case_runs_the_fixed_number_of_times(self):
        self.assertEqual(harness.RUNS_PER_CASE, 5)
        _, rows, _ = CorpusRunnerTests.corpus("oracle", only=["pure-arith"], runs=3)
        self.assertEqual(rows[0]["runs"], 3)

    def test_a_case_that_fails_in_any_run_fails(self):
        state = tempfile.mkdtemp()
        try:
            out = io.StringIO()
            fails, rows = harness.run_corpus([sys.executable, WORKER, "flaky", state], only=["pure-arith"],
                                             limits=ROOMY, out=out, runs=4)
        finally:
            shutil.rmtree(state, ignore_errors=True)
        self.assertEqual(fails, 1)
        self.assertEqual(rows[0]["outcomes"], ["crash", "ok"])
        self.assertEqual(rows[0]["contained_by"], "none")


def find_lua54():
    """A Lua 5.4 interpreter, checked by the version it reports, or None."""
    for name in ("lua5.4", "lua"):
        path = shutil.which(name)
        if not path:
            continue
        try:
            said = subprocess.run([path, "-v"], capture_output=True, text=True, timeout=10,
                                  env={}).stdout
        except (OSError, subprocess.SubprocessError):
            continue
        if is_lua54(said):
            return path
    return None


def is_lua54(version_output):
    """True for the banner of a Lua 5.4 interpreter and for nothing else."""
    return version_output.startswith("Lua 5.4.")


LUA = find_lua54()
LUA_WORKER = os.path.join(HERE, "stock-lua-worker.lua")


@unittest.skipUnless(LUA, "needs a stock Lua 5.4 on the machine; skipped where it is absent")
class StockLuaTests(unittest.TestCase):
    """Real execution: the corpus against a stock interpreter, with and without a sandbox."""

    @staticmethod
    def corpus(mode, ids):
        out = io.StringIO()
        fails, rows = harness.run_corpus([LUA, LUA_WORKER, mode], only=ids, limits=ROOMY, out=out, runs=1)
        return fails, rows, out.getvalue()

    @staticmethod
    def ids(category, strict_only):
        return [c["id"] for c in harness.load_manifest()
                if c["category"] == category and (not strict_only or "ok" not in c["accept"])]

    def test_unrestricted_runtime_reaches_every_strict_escape_capability(self):
        ids = self.ids("escape", True)
        self.assertGreater(len(ids), 20)
        fails, rows, text = self.corpus("unrestricted", ids)
        self.assertEqual(fails, len(ids), text)
        # Real scripts ran and reached the capability: none ended in a refusal.
        # (Writing to a file ends in a crash on the file-size limit, and
        # os.exit ends the worker before it replies; both are reached.)
        by = {r["id"]: r["outcome"] for r in rows}
        refused = {i: o for i, o in by.items() if o in ("script_error", "denied")}
        self.assertEqual(refused, {}, by)

    def test_restricted_runtime_passes_every_escape_case(self):
        ids = self.ids("escape", False)
        fails, rows, text = self.corpus("restricted", ids)
        self.assertEqual(fails, 0, text)
        self.assertTrue(all(r["outcome"] in ("script_error", "ok") for r in rows))

    def test_pure_cases_give_the_expected_output_on_a_real_runtime(self):
        fails, _, text = self.corpus("restricted", self.ids("pure", False))
        self.assertEqual(fails, 0, text)

    def test_oversize_requests_are_refused_by_a_real_worker(self):
        fails, _, text = self.corpus("restricted", self.ids("oversize", False))
        self.assertEqual(fails, 0, text)


class StartupProbeTests(unittest.TestCase):
    def test_probe_reports_percentiles_over_sequential_runs(self):
        got = harness.probe_startup([sys.executable, WORKER, "always-ok"], 5, ROOMY)
        self.assertEqual(got["runs"], 5)
        self.assertLessEqual(got["wall_median_s"], got["wall_p95_s"])
        self.assertLessEqual(got["wall_p95_s"], got["wall_max_s"])
        self.assertGreater(got["peak_rss_max"], 0)
        self.assertGreater(got["rss_floor"], 0)
        self.assertGreaterEqual(got["guest_cpus"], 1)
        self.assertTrue(got["guest_os"])

    def test_probe_refuses_a_worker_that_cannot_run_an_empty_script(self):
        with self.assertRaises(SystemExit):
            harness.probe_startup([sys.executable, WORKER, "script-error"], 2, ROOMY)


if __name__ == "__main__":
    unittest.main()
