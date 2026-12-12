//! Prints, for every reference workload at every costed block size, the
//! figures limits are sized from, and the measured draw time of every
//! registered rasterizer.
//!
//! `cargo run --release --example workload_report -- [FRAMES]`
//!
//! Columns: `ops` and `elements` are counted; `bound` is the sum of the
//! flatten and stroke segment bounds admission charges, `max_op` the largest
//! single op's bound; `actual` is the segments really produced and clipped.

#[path = "../tests/support/mod.rs"]
mod support;

use std::process::ExitCode;
use std::time::Instant;

use lumen_vector::clip::clip;
use lumen_vector::flatten::{DEFAULT_TOLERANCE, fill_segment_bound, flatten_fill};
use lumen_vector::stroke::{stroke, stroke_segment_bound};
use lumen_vector::{DisplayList, Op, Scratch, Surface, draw};
use support::registry;
use support::stats::summarize;
use support::workload::{sizes_for, workloads};

const MAX_FRAMES: usize = 10_000;

struct Figures {
    ops: usize,
    elements: usize,
    bound: u64,
    max_op: u64,
    actual: u64,
    max_op_actual: u64,
}

fn figures(list: &DisplayList) -> Figures {
    let tol = DEFAULT_TOLERANCE;
    let mut f = Figures {
        ops: list.ops().len(),
        elements: 0,
        bound: 0,
        max_op: 0,
        actual: 0,
        max_op_actual: 0,
    };
    for op in list.ops() {
        f.elements += op.path().elements().len();
        let mut flat = Vec::new();
        let b = match op {
            Op::Fill { path, .. } => {
                flatten_fill(path, tol, &mut flat);
                fill_segment_bound(path, tol)
            }
            Op::Stroke { path, style, .. } => {
                stroke(path, style, tol, &mut flat);
                stroke_segment_bound(path, style, tol)
            }
        };
        let mut clipped = Vec::new();
        clip(list.size(), &flat, &mut clipped);
        let a = u64::try_from(clipped.len()).unwrap_or(u64::MAX);
        f.bound += b;
        f.max_op = f.max_op.max(b);
        f.actual += a;
        f.max_op_actual = f.max_op_actual.max(a);
    }
    f
}

fn main() -> ExitCode {
    let frames = match std::env::args().nth(1) {
        None => 10,
        Some(arg) => match arg.parse::<usize>() {
            Ok(n) if (1..=MAX_FRAMES).contains(&n) => n,
            _ => {
                eprintln!("workload_report: FRAMES must be from 1 to {MAX_FRAMES}, not {arg:?}");
                return ExitCode::from(2);
            }
        },
    };
    println!(
        "| workload | block | ops | elements | bound | max_op bound | actual | max_op actual |"
    );
    println!("|---|---|---:|---:|---:|---:|---:|---:|");
    let mut timings = Vec::new();
    for w in workloads() {
        for size in sizes_for(&w.list) {
            let list = w.list.resized(size);
            let f = figures(&list);
            println!(
                "| {} | {}x{} | {} | {} | {} | {} | {} | {} |",
                w.name,
                size.width(),
                size.height(),
                f.ops,
                f.elements,
                f.bound,
                f.max_op,
                f.actual,
                f.max_op_actual
            );
            for mut entry in registry::all() {
                let mut samples = Vec::new();
                let mut scratch = Scratch::default();
                for i in 0..frames + 2 {
                    let mut surface = Surface::new(size);
                    let start = Instant::now();
                    let r = draw(
                        &list,
                        DEFAULT_TOLERANCE,
                        entry.rasterizer.as_mut(),
                        &mut surface,
                        &mut scratch,
                    );
                    let took = start.elapsed();
                    if r.is_err() {
                        eprintln!("FAIL {} on {}: draw refused", entry.name, w.name);
                        return ExitCode::FAILURE;
                    }
                    if i >= 2 {
                        samples.push(took);
                    }
                }
                if let Some(t) = summarize(&samples) {
                    timings.push((entry.name, w.name, size, t));
                }
            }
        }
    }
    if timings.is_empty() {
        eprintln!("workload_report: nothing was timed");
        return ExitCode::from(2);
    }
    println!();
    println!("| rasterizer | workload | block | median ms | p95 ms | worst ms |");
    println!("|---|---|---|---:|---:|---:|");
    for (r, w, s, t) in timings {
        let ms = |d: std::time::Duration| format!("{:.2}", d.as_secs_f64() * 1e3);
        println!(
            "| {r} | {w} | {}x{} | {} | {} | {} |",
            s.width(),
            s.height(),
            ms(t.median),
            ms(t.p95),
            ms(t.worst)
        );
    }
    ExitCode::SUCCESS
}
