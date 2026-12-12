//! The verdict for a vector drawing replaced every frame: it reads what a sender sent and
//! what the terminal presented, and says whether the 60 frames a second bar is met.
//!
//! Two logs come in, both plain CSV with a header line:
//!
//! * the sender's: `seq,sent_ms,bytes,status`, one line per put, `status` being `sent` or
//!   `refused`; the sequence number starts at 1 and the same number is drawn into the
//!   picture;
//! * the terminal's frame log (`LUMEN_FRAME_LOG`): `at_ms,draw_ms,convert_ms,present_ms`
//!   and a fifth column, `drawing_seq`, the number of the put whose picture the terminal was
//!   showing when the redraw ran (empty when there was no drawing). With a sender that puts in
//!   order from 1, a put it refused or dropped for rate leaves the count behind its
//!   sequence number, which the verdict reports as puts never applied.
//!
//! Every bar below has a reason beside it. A bar that cannot be judged (no frames, no
//! `drawing_seq` column) fails: a missing measurement never passes.
//!
//! Shared by the tests and the `vector_fps_verdict` example, so the guard that runs in CI
//! and the one that reads a real capture are the same code.

#![allow(dead_code, clippy::struct_field_names)]
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "statistics over a few thousand samples; no value comes near the limits"
)]

use std::fmt::Write as _;

/// One redraw of the window, from the terminal's frame log.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Redraw {
    /// Milliseconds since the first redraw when this one began.
    pub at_ms: f64,
    /// Drawing, converting and presenting, in milliseconds.
    pub draw_ms: f64,
    pub convert_ms: f64,
    pub present_ms: f64,
    /// The put the picture showed, if the log says.
    pub put: Option<u64>,
}

impl Redraw {
    /// The whole cost of the frame: what has to fit in a 60 Hz frame.
    #[must_use]
    pub fn total_ms(&self) -> f64 {
        self.draw_ms + self.convert_ms + self.present_ms
    }
}

/// Whether the terminal took a put.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Sent,
    Refused,
}

/// One put the sender made.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sent {
    pub seq: u64,
    pub sent_ms: f64,
    pub bytes: u64,
    pub status: Status,
}

/// A log that could not be read.
#[derive(Debug, PartialEq, Eq)]
pub struct LogError(pub String);

fn field<T: std::str::FromStr>(line: usize, name: &str, text: &str) -> Result<T, LogError> {
    text.trim()
        .parse()
        .map_err(|_| LogError(format!("line {line}: {name} is not a number: {text:?}")))
}

/// Read the terminal's frame log. `has_puts` says whether it had the `drawing_seq` column.
///
/// # Errors
/// A line with too few fields or a field that is not a number.
pub fn parse_frame_log(text: &str) -> Result<(Vec<Redraw>, bool), LogError> {
    let mut lines = text.lines().enumerate();
    let header = lines
        .next()
        .ok_or_else(|| LogError("the frame log is empty".into()))?
        .1;
    if !header.starts_with("at_ms,draw_ms,convert_ms,present_ms") {
        return Err(LogError(format!("not a frame log header: {header:?}")));
    }
    let has_puts = header.trim_end().ends_with(",drawing_seq");
    let mut out = Vec::new();
    for (i, line) in lines {
        let n = i + 1;
        if line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split(',').collect();
        if f.len() < 4 || (has_puts && f.len() < 5) {
            return Err(LogError(format!("line {n}: too few fields")));
        }
        let put = if has_puts && !f[4].trim().is_empty() {
            Some(field(n, "drawing_seq", f[4])?)
        } else {
            None
        };
        out.push(Redraw {
            at_ms: field(n, "at_ms", f[0])?,
            draw_ms: field(n, "draw_ms", f[1])?,
            convert_ms: field(n, "convert_ms", f[2])?,
            present_ms: field(n, "present_ms", f[3])?,
            put,
        });
    }
    Ok((out, has_puts))
}

/// Read the sender's log.
///
/// # Errors
/// A bad header, a line with too few fields, a number that is not one, or a status other
/// than `sent` or `refused`.
pub fn parse_sender_log(text: &str) -> Result<Vec<Sent>, LogError> {
    let mut lines = text.lines().enumerate();
    let header = lines
        .next()
        .ok_or_else(|| LogError("the sender log is empty".into()))?
        .1;
    if header.trim() != "seq,sent_ms,bytes,status" {
        return Err(LogError(format!("not a sender log header: {header:?}")));
    }
    let mut out = Vec::new();
    for (i, line) in lines {
        let n = i + 1;
        if line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split(',').collect();
        if f.len() != 4 {
            return Err(LogError(format!("line {n}: expected 4 fields")));
        }
        let status = match f[3].trim() {
            "sent" => Status::Sent,
            "refused" => Status::Refused,
            other => return Err(LogError(format!("line {n}: unknown status {other:?}"))),
        };
        out.push(Sent {
            seq: field(n, "seq", f[0])?,
            sent_ms: field(n, "sent_ms", f[1])?,
            bytes: field(n, "bytes", f[2])?,
            status,
        });
    }
    Ok(out)
}

/// One frame of a 60 Hz display, in milliseconds.
pub const FRAME_MS: f64 = 1000.0 / 60.0;
/// The slowest offered rate that still counts as a 60 Hz run.
pub const MIN_OFFERED_RATE: f64 = 59.0;
/// A redraw (draw, convert, present) over this is a missed frame: the 95th percentile must
/// be inside one frame, so at most one redraw in twenty may miss.
pub const P95_BAR_MS: f64 = FRAME_MS;
/// No single redraw may take two frames: one is a visible hitch.
pub const WORST_BAR_MS: f64 = 2.0 * FRAME_MS;
/// A gap between redraws over this (a frame and a half) is a stutter.
pub const STUTTER_GAP_MS: f64 = 1.5 * FRAME_MS;
/// The share of redraws or puts that may be stutters, drops or repeats: one in a hundred is
/// once every 1.7 seconds at 60 Hz, which is the most a producer should have to tolerate.
pub const SHARE_BAR: f64 = 0.01;
/// Puts that may still be on their way when the logs stop.
pub const IN_FLIGHT: usize = 3;
/// Admission and budgets from the frame design: a payload, puts a second for one drawing,
/// frames a second and bytes a second for the producer.
pub const PAYLOAD_BAR: u64 = 64 * 1024;
pub const PUTS_PER_SEC_BAR: u64 = 120;
pub const FRAMES_PER_SEC_BAR: u64 = 2_000;
pub const BYTES_PER_SEC_BAR: u64 = 8 * 1024 * 1024;

/// One line of the verdict.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub name: &'static str,
    /// What was measured, as text.
    pub value: String,
    /// What it had to be.
    pub bar: String,
    pub ok: bool,
}

/// The verdict: every measured line, and whether all held.
#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    pub lines: Vec<Line>,
}

impl Verdict {
    /// Whether every bar held.
    #[must_use]
    pub fn pass(&self) -> bool {
        !self.lines.is_empty() && self.lines.iter().all(|l| l.ok)
    }

    /// One line per bar, failing ones marked, then the total.
    #[must_use]
    pub fn report(&self) -> String {
        let mut s = String::new();
        for l in &self.lines {
            let _ = writeln!(
                s,
                "{}  {:<26} {}  (bar: {})",
                if l.ok { "ok  " } else { "FAIL" },
                l.name,
                l.value,
                l.bar
            );
        }
        let _ = writeln!(s, "{}", if self.pass() { "PASS" } else { "FAIL" });
        s
    }
}

/// The bars that depend on how fast the machine is: the offered rate, the frame times, the
/// stutters and the puts held over a frame. A run on a shared or slow machine can still check the rest.
const TIMING: [&str; 6] = [
    "offered rate",
    "redraw p95",
    "redraw worst",
    "stutters",
    "held frames",
    "redraw median",
];

/// Judge only what does not depend on the machine's speed: every put arrived and was
/// applied in order, nothing was refused, the budgets held, and the frame log can say
/// which put each redraw showed. For the small deterministic run in CI; the timing bars
/// belong to a run on a quiet, clean machine.
#[must_use]
pub fn judge_structure(redraws: &[Redraw], has_puts: bool, sent: &[Sent]) -> Verdict {
    let mut v = judge(redraws, has_puts, sent);
    v.lines.retain(|l| !TIMING.contains(&l.name));
    // A redraw that skipped a put is coalescing under load, not a defect of the path.
    v.lines.retain(|l| l.name != "dropped frames");
    v
}

/// Nearest-rank percentile of `sorted` (ascending), `p` in `0..=100`.
#[must_use]
pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = ((p / 100.0) * sorted.len() as f64).ceil().max(1.0) as usize;
    sorted[rank.min(sorted.len()) - 1]
}

/// The most puts (or bytes, as `weight`) in any one second of `times`, ascending.
fn busiest_second(times: &[f64], weight: impl Fn(usize) -> u64) -> u64 {
    let (mut best, mut sum, mut lo) = (0, 0_u64, 0);
    for hi in 0..times.len() {
        sum += weight(hi);
        while times[hi] - times[lo] >= 1000.0 {
            sum -= weight(lo);
            lo += 1;
        }
        best = best.max(sum);
    }
    best
}

fn line(name: &'static str, value: String, bar: String, ok: bool) -> Line {
    Line {
        name,
        value,
        bar,
        ok,
    }
}

/// The redraws from the first one that showed a put: what came before is the window
/// starting and the program starting, not a drawing being replaced. A count of 0 is a
/// drawing with no picture yet (its first draw is still on the worker, or it shows text),
/// so it is not a put on screen either. Everything counted by
/// the frame-time, stutter, drop and held bars starts here.
fn from_first_put(redraws: &[Redraw]) -> &[Redraw] {
    match redraws.iter().position(|r| r.put.is_some_and(|n| n > 0)) {
        Some(i) => &redraws[i..],
        None => redraws,
    }
}

/// Judge a run. `has_puts` says the frame log had a `drawing_seq` column.
#[must_use]
pub fn judge(redraws: &[Redraw], has_puts: bool, sent: &[Sent]) -> Verdict {
    let redraws = from_first_put(redraws);
    let mut lines = sender_lines(sent);
    if !redraw_lines(redraws, &mut lines) {
        return Verdict { lines };
    }
    put_lines(redraws, has_puts, sent, &mut lines);
    Verdict { lines }
}

/// The lines about what the sender offered and the budgets it had to keep.
fn sender_lines(sent: &[Sent]) -> Vec<Line> {
    let mut lines = Vec::new();
    // What was offered: a run below 60 puts a second proves nothing about 60 Hz.
    let taken: Vec<&Sent> = sent.iter().filter(|s| s.status == Status::Sent).collect();
    let span_s = match (sent.first(), sent.last()) {
        (Some(a), Some(b)) if b.sent_ms > a.sent_ms => (b.sent_ms - a.sent_ms) / 1000.0,
        _ => 0.0,
    };
    let offered = if span_s > 0.0 {
        (sent.len() as f64 - 1.0) / span_s
    } else {
        0.0
    };
    lines.push(line(
        "offered rate",
        format!("{offered:.1} puts/s over {span_s:.1} s"),
        format!(">= {MIN_OFFERED_RATE} puts/s"),
        offered >= MIN_OFFERED_RATE,
    ));
    // Gaps in the sender's own puts: when the machine itself stalls, the sender is late
    // too, at the same moment as the redraws. Reported, so a failing bar can be read
    // against the stalls that came with it.
    let sender_gaps: Vec<f64> = sent
        .windows(2)
        .map(|w| w[1].sent_ms - w[0].sent_ms)
        .collect();
    let late = sender_gaps.iter().filter(|g| **g > STUTTER_GAP_MS).count();
    let latest = sender_gaps.iter().copied().fold(0.0, f64::max);
    lines.push(line(
        "sender stalls",
        format!("{late} gaps over {STUTTER_GAP_MS:.1} ms, longest {latest:.0} ms"),
        "reported".into(),
        true,
    ));
    let refused = sent.len() - taken.len();
    lines.push(line(
        "refused puts",
        refused.to_string(),
        "0".into(),
        refused == 0,
    ));

    // The budgets the sender has to keep, from its own log.
    let times: Vec<f64> = sent.iter().map(|s| s.sent_ms).collect();
    let biggest = sent.iter().map(|s| s.bytes).max().unwrap_or(0);
    lines.push(line(
        "largest payload",
        format!("{biggest} bytes"),
        format!("<= {PAYLOAD_BAR}"),
        biggest <= PAYLOAD_BAR,
    ));
    let puts = busiest_second(&times, |_| 1);
    lines.push(line(
        "puts in the busiest second",
        puts.to_string(),
        format!("<= {PUTS_PER_SEC_BAR}"),
        puts <= PUTS_PER_SEC_BAR,
    ));
    // One drawing here, so the frame count is the put count; the frame budget is the
    // producer's, shared with everything else it sends.
    lines.push(line(
        "frames in the busiest second",
        puts.to_string(),
        format!("<= {FRAMES_PER_SEC_BAR}"),
        puts <= FRAMES_PER_SEC_BAR,
    ));
    let bytes = busiest_second(&times, |i| sent[i].bytes);
    lines.push(line(
        "bytes in the busiest second",
        bytes.to_string(),
        format!("<= {BYTES_PER_SEC_BAR}"),
        bytes <= BYTES_PER_SEC_BAR,
    ));

    lines
}

/// The lines about frame times; false when there were no redraws to judge.
fn redraw_lines(redraws: &[Redraw], lines: &mut Vec<Line>) -> bool {
    if redraws.is_empty() {
        lines.push(line("redraws", "none".into(), ">= 1".into(), false));
        return false;
    }
    let mut totals: Vec<f64> = redraws.iter().map(Redraw::total_ms).collect();
    totals.sort_by(f64::total_cmp);
    let median = percentile(&totals, 50.0);
    let p95 = percentile(&totals, 95.0);
    let worst = totals.last().copied().unwrap_or(0.0);
    lines.push(line(
        "redraw median",
        format!("{median:.2} ms"),
        "reported".into(),
        true,
    ));
    lines.push(line(
        "redraw p95",
        format!("{p95:.2} ms"),
        format!("<= {P95_BAR_MS:.2} ms"),
        p95 <= P95_BAR_MS,
    ));
    lines.push(line(
        "redraw worst",
        format!("{worst:.2} ms"),
        format!("<= {WORST_BAR_MS:.2} ms"),
        worst <= WORST_BAR_MS,
    ));
    let stutters = redraws
        .windows(2)
        .filter(|w| w[1].at_ms - w[0].at_ms > STUTTER_GAP_MS)
        .count();
    let gaps = redraws.len().saturating_sub(1).max(1);
    let stutter_share = stutters as f64 / gaps as f64;
    lines.push(line(
        "stutters",
        format!("{stutters} of {gaps} gaps over {STUTTER_GAP_MS:.1} ms"),
        format!("<= {:.0}%", SHARE_BAR * 100.0),
        stutter_share <= SHARE_BAR,
    ));
    true
}

/// The lines about dropped and repeated frames.
fn put_lines(redraws: &[Redraw], has_puts: bool, sent: &[Sent], lines: &mut Vec<Line>) {
    let taken: Vec<&Sent> = sent.iter().filter(|s| s.status == Status::Sent).collect();
    // Dropped and repeated frames need to know which put each redraw showed.
    if !has_puts {
        lines.push(line(
            "dropped and repeated",
            "the frame log has no drawing_seq column".into(),
            "judged".into(),
            false,
        ));
        return;
    }
    let shown: Vec<u64> = redraws.iter().filter_map(|r| r.put).collect();
    if shown.is_empty() {
        lines.push(line(
            "dropped and repeated",
            "no redraw showed a put".into(),
            "judged".into(),
            false,
        ));
        return;
    }
    // A put number skipped between two shown puts, that the sender did send, is a dropped
    // frame. A redraw that shows the put the one before showed is only an extra paint of
    // the same picture: it costs time but the eye sees no change, so it is reported and
    // not judged. What the eye does see is a put held for more than a frame and a half, so
    // the time from each put's first redraw to the next put's is the thing to bound.
    let accepted: std::collections::HashSet<u64> = taken.iter().map(|s| s.seq).collect();
    let mut extra = 0_usize;
    let mut dropped = 0_usize;
    let mut held = 0_usize;
    let mut changes = 0_usize;
    let mut last: Option<(f64, u64)> = None;
    for r in redraws {
        let Some(n) = r.put else { continue };
        match last {
            Some((_, prev)) if n == prev => extra += 1,
            Some((at, prev)) if n > prev => {
                dropped += ((prev + 1)..n).filter(|k| accepted.contains(k)).count();
                changes += 1;
                if r.at_ms - at > STUTTER_GAP_MS {
                    held += 1;
                }
                last = Some((r.at_ms, n));
            }
            Some(_) => {}
            None => last = Some((r.at_ms, n)),
        }
    }
    let wanted = taken.len().max(1);
    // Puts the terminal never applied: the sender made them and the count stayed short of
    // them. A few at the very end may still be in flight when the log stops.
    let applied = shown.iter().copied().max().unwrap_or(0) as usize;
    let unapplied = taken.len().saturating_sub(applied);
    let allowed = (SHARE_BAR * taken.len() as f64).ceil() as usize + IN_FLIGHT;
    lines.push(line(
        "puts never applied",
        format!("{unapplied} of {} puts", taken.len()),
        format!("<= {allowed}"),
        unapplied <= allowed,
    ));
    lines.push(line(
        "dropped frames",
        format!("{dropped} of {} puts", taken.len()),
        format!("<= {:.0}%", SHARE_BAR * 100.0),
        dropped as f64 / wanted as f64 <= SHARE_BAR,
    ));
    lines.push(line(
        "held frames",
        format!("{held} of {changes} puts held over {STUTTER_GAP_MS:.1} ms"),
        format!("<= {:.0}%", SHARE_BAR * 100.0),
        held as f64 / changes.max(1) as f64 <= SHARE_BAR,
    ));
    lines.push(line(
        "extra redraws",
        format!(
            "{extra} of {} redraws showed the same put again",
            shown.len()
        ),
        "reported".into(),
        true,
    ));
}
