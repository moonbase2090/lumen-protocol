//! The 60 frames a second verdict, checked on logs made up to hit each bar on its own.

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    reason = "a test over made-up logs"
)]

#[path = "fps_support/mod.rs"]
mod fps;

use fps::{Redraw, Sent, Status, judge, parse_frame_log, parse_sender_log, percentile};

/// A clean 60 Hz run of `n` puts: 16.667 ms apart, 2 ms per redraw, each redraw showing the
/// newest put, 1 KiB a put.
fn clean(n: u64) -> (Vec<Redraw>, Vec<Sent>) {
    let step = 1000.0 / 60.0;
    let redraws = (1..=n)
        .map(|i| Redraw {
            at_ms: i as f64 * step + 1.0,
            draw_ms: 1.0,
            convert_ms: 0.5,
            present_ms: 0.5,
            put: Some(i),
        })
        .collect();
    let sent = (1..=n)
        .map(|i| Sent {
            seq: i,
            sent_ms: i as f64 * step,
            bytes: 1024,
            status: Status::Sent,
        })
        .collect();
    (redraws, sent)
}

fn failing(v: &fps::Verdict) -> Vec<&'static str> {
    v.lines.iter().filter(|l| !l.ok).map(|l| l.name).collect()
}

#[test]
fn a_clean_run_passes() {
    let (r, s) = clean(600);
    let v = judge(&r, true, &s);
    assert!(v.pass(), "{}", v.report());
    assert!(v.report().ends_with("PASS\n"));
}

#[test]
fn a_slow_tail_fails_the_p95_and_the_worst() {
    let (mut r, s) = clean(600);
    for x in r.iter_mut().step_by(10) {
        x.present_ms = 40.0;
    }
    let v = judge(&r, true, &s);
    assert!(!v.pass());
    assert!(failing(&v).contains(&"redraw p95"), "{}", v.report());
    assert!(failing(&v).contains(&"redraw worst"));
}

#[test]
fn one_hitch_fails_the_worst_alone() {
    let (mut r, s) = clean(600);
    r[300].present_ms = 40.0;
    let v = judge(&r, true, &s);
    assert_eq!(failing(&v), ["redraw worst"], "{}", v.report());
}

#[test]
fn a_gap_between_redraws_is_a_stutter() {
    let (mut r, s) = clean(600);
    for x in r.iter_mut().skip(300).step_by(20) {
        x.at_ms += 20.0;
    }
    let v = judge(&r, true, &s);
    assert!(failing(&v).contains(&"stutters"), "{}", v.report());
}

#[test]
fn skipped_puts_are_dropped_frames_and_a_same_put_twice_is_a_repeat() {
    let (mut r, s) = clean(600);
    // Every 25th redraw shows the put after next, so one put goes unseen each time.
    for i in (25..600).step_by(25) {
        r[i].put = Some(i as u64 + 2);
        r[i + 1].put = Some(i as u64 + 2);
    }
    let v = judge(&r, true, &s);
    let names = failing(&v);
    assert!(names.contains(&"dropped frames"), "{}", v.report());
    assert!(names.contains(&"held frames"), "{}", v.report());
}

#[test]
fn a_put_the_sender_never_made_is_not_a_drop() {
    let (r, mut s) = clean(600);
    // Puts 100 to 119 were refused; the terminal could not show them.
    for x in &mut s[99..119] {
        x.status = Status::Refused;
    }
    let mut r = r;
    r.drain(99..119);
    let v = judge(&r, true, &s);
    assert_eq!(failing(&v), ["refused puts"], "{}", v.report());
}

#[test]
fn a_slow_sender_is_not_a_60_hz_run() {
    let (r, mut s) = clean(600);
    for x in &mut s {
        x.sent_ms *= 1.5;
    }
    let v = judge(&r, true, &s);
    assert!(failing(&v).contains(&"offered rate"), "{}", v.report());
}

#[test]
fn a_fast_sender_breaks_the_put_rate_and_a_big_put_the_payload() {
    let (r, mut s) = clean(600);
    for x in &mut s {
        x.sent_ms /= 2.0;
    }
    s[10].bytes = 70_000;
    let v = judge(&r, true, &s);
    let names = failing(&v);
    assert!(
        names.contains(&"puts in the busiest second"),
        "{}",
        v.report()
    );
    assert!(names.contains(&"largest payload"));
}

#[test]
fn bytes_a_second_over_the_budget_fail() {
    let (r, mut s) = clean(600);
    for x in &mut s {
        x.bytes = 140_000;
    }
    let v = judge(&r, true, &s);
    assert!(
        failing(&v).contains(&"bytes in the busiest second"),
        "{}",
        v.report()
    );
}

#[test]
fn what_cannot_be_judged_fails() {
    let (_, s) = clean(100);
    let v = judge(&[], true, &s);
    assert!(!v.pass());
    let (r, s) = clean(100);
    let v = judge(&r, false, &s);
    assert!(
        failing(&v).contains(&"dropped and repeated"),
        "{}",
        v.report()
    );
    let v = judge(&r, true, &[]);
    assert!(!v.pass());
    let blind: Vec<Redraw> = r.iter().map(|x| Redraw { put: None, ..*x }).collect();
    assert!(!judge(&blind, true, &s).pass());
}

#[test]
fn the_logs_parse_and_a_bad_line_is_named() {
    let frame =
        "at_ms,draw_ms,convert_ms,present_ms,drawing_seq\n1.0,1.0,0.5,0.5,7\n17.7,1,0.5,0.5,\n";
    let (r, has) = parse_frame_log(frame).unwrap();
    assert!(has);
    assert_eq!(r.len(), 2);
    assert_eq!((r[0].put, r[1].put), (Some(7), None));
    let (r, has) = parse_frame_log("at_ms,draw_ms,convert_ms,present_ms\n1,1,1,1\n").unwrap();
    assert!(!has && r[0].put.is_none());
    assert!(parse_frame_log("").is_err());
    assert!(parse_frame_log("nonsense\n").is_err());
    let bad = parse_frame_log("at_ms,draw_ms,convert_ms,present_ms\n1,x,1,1\n").unwrap_err();
    assert!(
        bad.0.contains("line 2") && bad.0.contains("draw_ms"),
        "{bad:?}"
    );
    let sender = "seq,sent_ms,bytes,status\n1,0.0,900,sent\n2,16.7,900,refused\n";
    let s = parse_sender_log(sender).unwrap();
    assert_eq!(s[1].status, Status::Refused);
    assert!(parse_sender_log("seq,sent_ms,bytes,status\n1,0,9,maybe\n").is_err());
    assert!(parse_sender_log("seq,sent_ms,bytes,status\n1,0,9\n").is_err());
}

#[test]
fn percentiles_are_nearest_rank() {
    let v: Vec<f64> = (1..=100).map(f64::from).collect();
    assert_eq!(percentile(&v, 50.0), 50.0);
    assert_eq!(percentile(&v, 95.0), 95.0);
    assert_eq!(percentile(&v, 100.0), 100.0);
    assert_eq!(percentile(&[], 95.0), 0.0);
}

#[test]
fn puts_the_terminal_never_applied_fail() {
    let (mut r, s) = clean(600);
    // The terminal stopped applying after put 400: the count stays there.
    for x in &mut r[400..] {
        x.put = Some(400);
    }
    let v = judge(&r, true, &s);
    assert!(
        failing(&v).contains(&"puts never applied"),
        "{}",
        v.report()
    );
    // A few in flight at the end are fine.
    let (mut r, s) = clean(600);
    r.truncate(598);
    assert!(judge(&r, true, &s).pass());
}

#[test]
fn the_structure_verdict_ignores_speed_but_not_a_missing_put() {
    let (mut r, s) = clean(600);
    for x in &mut r {
        x.present_ms = 90.0;
    }
    assert!(!judge(&r, true, &s).pass());
    let v = fps::judge_structure(&r, true, &s);
    assert!(v.pass(), "{}", v.report());
    // A put held for several frames is a speed matter too.
    let (mut slow, s2) = clean(600);
    for (k, x) in slow.iter_mut().enumerate() {
        x.at_ms += (k / 20) as f64 * 40.0;
    }
    let v = judge(&slow, true, &s2);
    assert!(failing(&v).contains(&"held frames"), "{}", v.report());
    assert!(fps::judge_structure(&slow, true, &s2).pass());
    // The counter stalling is a defect at any speed.
    for x in &mut r[400..] {
        x.put = Some(400);
    }
    assert!(!fps::judge_structure(&r, true, &s).pass());
    // And so is a log that cannot say which put was shown.
    assert!(!fps::judge_structure(&r, false, &s).pass());
}

#[test]
fn redraws_before_the_first_put_are_not_judged_but_the_first_put_is() {
    let (mut r, s) = clean(600);
    // The window's own start-up: slow redraws with no drawing yet.
    let mut before: Vec<Redraw> = (0..5)
        .map(|i| Redraw {
            at_ms: f64::from(i) * 100.0 - 600.0,
            draw_ms: 5.0,
            convert_ms: 1.0,
            present_ms: 60.0,
            put: None,
        })
        .collect();
    before.append(&mut r);
    assert!(
        judge(&before, true, &s).pass(),
        "{}",
        judge(&before, true, &s).report()
    );
    // The first redraw that shows a put counts.
    before[5].present_ms = 60.0;
    assert!(!judge(&before, true, &s).pass());
}

#[test]
fn redraws_showing_only_text_before_the_first_picture_are_not_judged() {
    let (mut r, s) = clean(600);
    // The drawing exists (a count of 0) but its first draw is still on the worker, so the
    // window shows only the alternative text; those redraws are slow but are not a replace.
    let mut before: Vec<Redraw> = (0..5)
        .map(|i| Redraw {
            at_ms: f64::from(i) * 100.0 - 600.0,
            draw_ms: 5.0,
            convert_ms: 1.0,
            present_ms: 60.0,
            put: Some(0),
        })
        .collect();
    before.append(&mut r);
    let v = judge(&before, true, &s);
    assert!(v.pass(), "{}", v.report());
    // The first redraw with a picture counts.
    before[5].present_ms = 60.0;
    assert!(!judge(&before, true, &s).pass());
}
