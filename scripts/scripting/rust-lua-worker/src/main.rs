//! A candidate worker for the scripting spike: a pure-Rust Lua through one
//! feature per candidate (`lunita`, `piccolo`, `luars`, `omnilua`), speaking the
//! pipe protocol in `docs/scripting/design-record.md`.
//!
//! One request on stdin, one reply on stdout, then exit. Each candidate module
//! exposes `run(script, input, budget)` and uses that candidate's own way of
//! bounding time and memory. The shared part here is the protocol, the size
//! caps, the watchdog thread and the reply.

#![forbid(unsafe_code)]

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[cfg(feature = "luars")]
mod luars_run;
#[cfg(feature = "lunita")]
mod lunita_run;
#[cfg(feature = "omnilua")]
mod omnilua_run;
#[cfg(feature = "piccolo")]
mod piccolo_run;

#[cfg(feature = "luars")]
use luars_run as candidate;
#[cfg(feature = "lunita")]
use lunita_run as candidate;
#[cfg(feature = "omnilua")]
use omnilua_run as candidate;
#[cfg(feature = "piccolo")]
use piccolo_run as candidate;

const SCRIPT_CAP: u64 = 1 << 20;
const INPUT_CAP: u64 = 1 << 20;
pub const OUT_CAP: usize = 1 << 20;
const ERR_CAP: usize = 4096;

/// The heap the worker allows itself, under the host's 64 MiB cap.
pub const HEAP_LIMIT: usize = 32 << 20;

/// The default wall-clock budget per call. `--budget-ms N` changes it, which is
/// how a frame budget (16 ms, say) is tried without another build.
const DEFAULT_BUDGET: Duration = Duration::from_millis(100);

/// How long after the budget the watchdog thread waits before it ends the run
/// itself. A stackless VM stops between steps, so this is a backstop for a
/// single step that does not return.
const GRACE: Duration = Duration::from_millis(50);

pub const OK: u8 = 0;
pub const MALFORMED: u8 = 1;
pub const SCRIPT_ERROR: u8 = 2;
pub const LIMIT: u8 = 3;
pub const DENIED: u8 = 4;
pub const INTERNAL: u8 = 5;

static REPLIED: AtomicBool = AtomicBool::new(false);

/// Ends the run with a `limit` reply.
pub fn stop(reason: &str) -> ! {
    reply(LIMIT, reason.as_bytes())
}

pub fn reply(status: u8, out: &[u8]) -> ! {
    if REPLIED.swap(true, Ordering::SeqCst) {
        loop {
            std::thread::park();
        }
    }
    let out = if status != OK && out.len() > ERR_CAP {
        &out[..ERR_CAP]
    } else {
        out
    };
    let mut head = Vec::with_capacity(16);
    head.extend_from_slice(b"LSCR");
    head.push(status);
    head.extend_from_slice(&[0, 0, 0]);
    head.extend_from_slice(&(out.len() as u64).to_le_bytes());
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(&head);
    let _ = stdout.write_all(out);
    let _ = stdout.flush();
    std::process::exit(0)
}

fn read_request() -> (Vec<u8>, Vec<u8>) {
    let mut stdin = std::io::stdin().lock();
    let mut head = [0u8; 24];
    if stdin.read_exact(&mut head).is_err() {
        reply(MALFORMED, b"short request");
    }
    if &head[..4] != b"LSCQ" || head[4] != 1 || head[5..8] != [0, 0, 0] {
        reply(MALFORMED, b"bad header");
    }
    let script_len = u64::from_le_bytes(head[8..16].try_into().unwrap());
    let input_len = u64::from_le_bytes(head[16..24].try_into().unwrap());
    if script_len > SCRIPT_CAP || input_len > INPUT_CAP {
        reply(MALFORMED, b"over cap");
    }
    let mut script = vec![0u8; script_len as usize];
    let mut input = vec![0u8; input_len as usize];
    if stdin.read_exact(&mut script).is_err() || stdin.read_exact(&mut input).is_err() {
        reply(MALFORMED, b"short body");
    }
    let mut extra = [0u8; 1];
    if matches!(stdin.read(&mut extra), Ok(n) if n > 0) {
        reply(MALFORMED, b"extra bytes");
    }
    (script, input)
}

/// Turns the text of an error into a status.
pub fn classify_text(text: &str) -> u8 {
    if text.contains("limit exceeded")
        || text.contains("stack overflow")
        || text.contains("not enough memory")
        || text.contains("out of memory")
        || text.contains("instruction limit")
        || text.contains("time budget")
        || text.contains("too complex")
        || text.contains("budget exhausted")
        || text.contains("memory budget")
    {
        LIMIT
    } else if text.contains("denied") {
        DENIED
    } else {
        SCRIPT_ERROR
    }
}

pub fn truncate(mut text: String) -> Vec<u8> {
    if let Some(end) = text.char_indices().nth(1000).map(|(i, _)| i) {
        text.truncate(end);
    }
    text.into_bytes()
}

fn budget_from_args() -> Duration {
    let args: Vec<String> = std::env::args().collect();
    match args.iter().position(|a| a == "--budget-ms") {
        Some(i) => args
            .get(i + 1)
            .and_then(|v| v.parse::<u64>().ok())
            .map(Duration::from_millis)
            .unwrap_or(DEFAULT_BUDGET),
        None => DEFAULT_BUDGET,
    }
}

fn main() {
    let budget = budget_from_args();
    let (script, input) = read_request();
    if !std::env::args().any(|a| a == "--soft-only") {
        let _ = std::thread::Builder::new()
            .stack_size(128 << 10)
            .spawn(move || {
                std::thread::sleep(budget + GRACE);
                stop("time budget (watchdog)");
            });
    }
    let (status, out) = candidate::run(&script, &input, budget);
    if status == OK && out.len() > OUT_CAP {
        reply(LIMIT, b"output over the cap");
    }
    reply(status, &out)
}
