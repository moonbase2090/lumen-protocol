//! The sender for the 60 frames a second proof: run it inside Bright and it replaces one
//! gradient chart, in place, at a fixed rate:
//! `vector_fps_send [--seconds N] [--rate HZ] [--place grid|flow] [--no-alt] --log SENDER_LOG`.
//!
//! Every put is a real Track 0 type 0x86 frame made by the real wire encoder. Frames are
//! paced against a deadline, not by sleeping after each one, and when the program ends it
//! says how many it sent and the rate it reached: a run that could not offer 60 puts a
//! second is not a 60 Hz run, and the verdict says so. The log it writes is what
//! `vector_fps_verdict` reads with the terminal's frame log.

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a count of frames and seconds, checked to be small"
)]

#[path = "../tests/fps_support/sender.rs"]
mod sender;

use sender::Where;
use std::io::Write;
use std::time::{Duration, Instant};

struct Options {
    seconds: f64,
    rate: f64,
    at: Where,
    log: String,
    alt: bool,
}

fn parse() -> Result<Options, String> {
    let mut o = Options {
        seconds: 10.0,
        rate: 60.0,
        at: Where::Grid,
        log: String::new(),
        alt: true,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = |name: &str| args.next().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--seconds" => o.seconds = value("--seconds")?.parse().map_err(|_| "bad --seconds")?,
            "--rate" => o.rate = value("--rate")?.parse().map_err(|_| "bad --rate")?,
            "--place" => {
                o.at = match value("--place")?.as_str() {
                    "flow" => Where::Flow,
                    "grid" => Where::Grid,
                    other => return Err(format!("unknown place {other:?}")),
                }
            }
            "--log" => o.log = value("--log")?,
            "--no-alt" => o.alt = false,
            other => return Err(format!("unexpected argument {other}")),
        }
    }
    if o.log.is_empty() {
        return Err("--log SENDER_LOG is required".into());
    }
    if !(o.seconds > 0.0 && o.seconds <= 3600.0 && o.rate >= 1.0 && o.rate <= 1000.0) {
        return Err("--seconds must be in (0, 3600] and --rate in [1, 1000]".into());
    }
    Ok(o)
}

fn run(o: &Options) -> Result<(u64, f64), String> {
    let mut log = std::io::BufWriter::new(
        std::fs::File::create(&o.log).map_err(|e| format!("{}: {e}", o.log))?,
    );
    writeln!(log, "seq,sent_ms,bytes,status").map_err(|e| e.to_string())?;
    let total = (o.seconds * o.rate).round() as u64;
    let step = Duration::from_secs_f64(1.0 / o.rate);
    let mut out = std::io::stdout().lock();
    // Bright draws a vector frame only on the alternate screen, so switch to it and let that
    // take effect before the first put: a frame in the same read as the switch is judged by
    // the old state.
    if o.alt {
        out.write_all(b"\x1b[?1049h\x1b[?25l\x1b[2J")
            .and_then(|()| out.flush())
            .map_err(|e| e.to_string())?;
        std::thread::sleep(Duration::from_millis(300));
    }
    let begin = Instant::now();
    for seq in 1..=total {
        // Build the frame before waiting, so the time it takes is not part of the pacing.
        let bytes = sender::frame_bytes(seq, o.at).ok_or("could not build a frame")?;
        let due = begin + step * u32::try_from(seq - 1).map_err(|_| "too many frames")?;
        while Instant::now() < due {
            std::thread::sleep(Duration::from_micros(200));
        }
        let at = begin.elapsed().as_secs_f64() * 1000.0;
        out.write_all(&bytes)
            .and_then(|()| out.flush())
            .map_err(|e| e.to_string())?;
        writeln!(log, "{seq},{at:.3},{},sent", bytes.len()).map_err(|e| e.to_string())?;
        // Flush now and then, outside the timed write, so a run that is cut short keeps
        // its log.
        if seq % 60 == 0 {
            log.flush().map_err(|e| e.to_string())?;
        }
    }
    let elapsed = begin.elapsed().as_secs_f64();
    if o.alt {
        out.write_all(b"\x1b[?25h\x1b[?1049l")
            .and_then(|()| out.flush())
            .map_err(|e| e.to_string())?;
    }
    log.flush().map_err(|e| e.to_string())?;
    Ok((total, elapsed))
}

fn main() {
    let options = match parse() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("vector_fps_send: {e}");
            std::process::exit(2);
        }
    };
    match run(&options) {
        Ok((frames, secs)) => eprintln!(
            "vector_fps_send: {frames} puts in {secs:.2} s: {:.1} puts/s",
            frames as f64 / secs
        ),
        Err(e) => {
            eprintln!("vector_fps_send: {e}");
            std::process::exit(1);
        }
    }
}
