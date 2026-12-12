//! The 60 frames a second verdict for a vector drawing replaced every frame:
//! `cargo run --release -p lumen-vector --example vector_fps_verdict -- SENDER_LOG FRAME_LOG`.
//!
//! `SENDER_LOG` is what the sender wrote (`seq,sent_ms,bytes,status`); `FRAME_LOG` is the
//! file the terminal wrote when started with `LUMEN_FRAME_LOG` set, with its `drawing_seq`
//! column. One line per bar is printed, then PASS or FAIL.
//!
//! Exit status: 0 when every bar held, 1 when one did not, 2 when a log cannot be read.

#[path = "../tests/fps_support/mod.rs"]
mod fps;

fn read(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
}

fn run(sender: &str, frames: &str) -> Result<fps::Verdict, String> {
    let sent = fps::parse_sender_log(&read(sender)?).map_err(|e| format!("{sender}: {}", e.0))?;
    let (redraws, has_puts) =
        fps::parse_frame_log(&read(frames)?).map_err(|e| format!("{frames}: {}", e.0))?;
    Ok(fps::judge(&redraws, has_puts, &sent))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [sender, frames] = args.as_slice() else {
        eprintln!("usage: vector_fps_verdict SENDER_LOG FRAME_LOG");
        std::process::exit(2);
    };
    match run(sender, frames) {
        Ok(verdict) => {
            print!("{}", verdict.report());
            std::process::exit(i32::from(!verdict.pass()));
        }
        Err(message) => {
            eprintln!("vector_fps_verdict: {message}");
            std::process::exit(2);
        }
    }
}
