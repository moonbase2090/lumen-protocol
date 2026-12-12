//! Times every rasterizer on every case and asserts the frame budget.
//!
//! `cargo run --release --example vector_bench -- [FRAMES]` prints a markdown table of median, p95 and worst
//! per frame and exits 1 if any case at the 200 by 24 cell block has a worst
//! frame of 16 ms or more. Run it in release mode in a clean VM for the
//! numbers that count.

#[path = "../tests/support/mod.rs"]
mod support;

use std::process::ExitCode;

use support::corpus::{bench_size, cases};
use support::registry;
use support::stats::{FRAME_BUDGET, time_fill};

const WARMUP: usize = 5;
const DEFAULT_FRAMES: usize = 200;
const MAX_FRAMES: usize = 100_000;

fn micros(d: std::time::Duration) -> String {
    format!("{:.1}", d.as_secs_f64() * 1e6)
}

fn main() -> ExitCode {
    let frames = match std::env::args().nth(1) {
        None => DEFAULT_FRAMES,
        Some(arg) => match arg.parse::<usize>() {
            Ok(n) if (1..=MAX_FRAMES).contains(&n) => n,
            _ => {
                eprintln!(
                    "vector_bench: FRAMES must be a number from 1 to {MAX_FRAMES}, not {arg:?}"
                );
                return ExitCode::from(2);
            }
        },
    };
    let (Ok(bench), Ok(cases)) = (bench_size(), cases()) else {
        eprintln!("vector_bench: the corpus block size is out of range");
        return ExitCode::from(2);
    };
    println!("| rasterizer | case | segments | median us | p95 us | worst us |");
    println!("|---|---|---:|---:|---:|---:|");
    let mut failed = false;
    let mut measured = 0usize;
    for mut entry in registry::all() {
        for case in &cases {
            let segments = case.segments();
            match time_fill(
                entry.rasterizer.as_mut(),
                case.size,
                &segments,
                case.rule,
                WARMUP,
                frames,
            ) {
                Ok(Some(t)) => {
                    measured += 1;
                    println!(
                        "| {} | {} | {} | {} | {} | {} |",
                        entry.name,
                        case.name,
                        segments.len(),
                        micros(t.median),
                        micros(t.p95),
                        micros(t.worst)
                    );
                    if case.size == bench && t.worst >= FRAME_BUDGET {
                        eprintln!(
                            "FAIL {} on {}: worst {} us is not under {} ms",
                            entry.name,
                            case.name,
                            micros(t.worst),
                            FRAME_BUDGET.as_millis()
                        );
                        failed = true;
                    }
                }
                Ok(None) => {
                    eprintln!("FAIL {} on {}: no frames were timed", entry.name, case.name);
                    failed = true;
                }
                Err(e) => {
                    eprintln!("FAIL {} on {}: {e}", entry.name, case.name);
                    failed = true;
                }
            }
        }
    }
    if measured == 0 {
        eprintln!("vector_bench: nothing was measured (no rasterizers or cases)");
        return ExitCode::from(2);
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
