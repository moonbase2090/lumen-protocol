//! A candidate worker for the scripting spike: Luau or stock Lua 5.4 through
//! `mlua`, speaking the pipe protocol in `docs/scripting/design-record.md`.
//!
//! One request on stdin, one reply on stdout, then exit. The runtime is built
//! with no standard library that reaches the system, the dangerous globals are
//! removed, and the worker enforces its own memory limit and its own time
//! budget, so the host's limits are only a backstop.

#[cfg(not(feature = "luau"))]
use mlua::HookTriggers;
use mlua::{Error, Lua, LuaOptions, MultiValue, StdLib, Value, VmState};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::time::{Duration, Instant};

const SCRIPT_CAP: u64 = 1 << 20;
const INPUT_CAP: u64 = 1 << 20;
const OUT_CAP: usize = 1 << 20;
const ERR_CAP: usize = 4096;

/// The Lua heap the worker allows itself, under the host's 64 MiB cap.
const HEAP_LIMIT: usize = 32 << 20;

/// How long a script may run, in wall-clock time. This is the per-frame style
/// budget: a build can set another value with `LUA_WORKER_BUDGET_MS`.
const BUDGET: Duration = Duration::from_millis(match option_env!("LUA_WORKER_BUDGET_MS") {
    Some(text) => parse_ms(text),
    None => 100,
});

const fn parse_ms(text: &str) -> u64 {
    let bytes = text.as_bytes();
    let mut n = 0u64;
    let mut i = 0;
    while i < bytes.len() {
        n = n * 10 + (bytes[i] - b'0') as u64;
        i += 1;
    }
    n
}

/// How long after the budget the watchdog thread waits before it ends the run
/// itself. It covers what no hook can reach: a long C call (a pattern match)
/// and a finalizer, where Lua turns hooks off.
const GRACE: Duration = Duration::from_millis(50);

/// The most Lua instructions (Lua 5.4) or interrupt points (Luau: function
/// calls and loop back-edges) a script may run. It bounds the work even on a
/// loaded host, where the wall-clock budget would fire for the wrong reason.
const WORK_CAP: u64 = match option_env!("LUA_WORKER_WORK_CAP") {
    Some(text) => parse_ms(text),
    None => {
        if cfg!(feature = "luau") {
            1_000_000
        } else {
            10_000_000
        }
    }
};

/// Instructions between two hook calls on Lua 5.4.
#[cfg(not(feature = "luau"))]
const HOOK_STEP: u64 = 1000;

const OK: u8 = 0;
const MALFORMED: u8 = 1;
const SCRIPT_ERROR: u8 = 2;
const LIMIT: u8 = 3;
const DENIED: u8 = 4;
const INTERNAL: u8 = 5;

/// Why the time check stopped the script (0 means it did not).
static STOPPED: AtomicU8 = AtomicU8::new(0);

/// Set once one thread has started its reply, so the watchdog and the main
/// thread can never both write one.
static REPLIED: AtomicBool = AtomicBool::new(false);

/// `--soft-only`: do not end the run from the hook or the watchdog. The script
/// then sees the budget as an ordinary error. This is the pre-hardening
/// behaviour, kept to show what the host's own limits have to catch.
static SOFT_ONLY: AtomicBool = AtomicBool::new(false);

/// Work done so far, in the units of `WORK_CAP`.
static WORK: AtomicU64 = AtomicU64::new(0);

/// The budget ran out: the script does not get to handle this. The reply is
/// written and the process ends, so nothing the script holds survives.
fn stop(reason: &str) -> ! {
    reply(LIMIT, reason.as_bytes())
}

fn reply(status: u8, out: &[u8]) -> ! {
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

#[cfg(feature = "luau")]
fn libs() -> StdLib {
    StdLib::COROUTINE
        | StdLib::TABLE
        | StdLib::STRING
        | StdLib::UTF8
        | StdLib::MATH
        | StdLib::BIT
        | StdLib::BUFFER
}

#[cfg(all(feature = "lua54", not(feature = "luau")))]
fn libs() -> StdLib {
    StdLib::COROUTINE | StdLib::TABLE | StdLib::STRING | StdLib::UTF8 | StdLib::MATH
}

/// Globals a script must not have, whatever the standard libraries brought.
const REMOVED: &[&str] = &[
    "load",
    "loadstring",
    "loadfile",
    "dofile",
    "require",
    "collectgarbage",
    "module",
    "newproxy",
    "gcinfo",
    "io",
    "os",
    "package",
    "debug",
    "ffi",
    "jit",
];

fn build(input: &[u8]) -> mlua::Result<Lua> {
    let lua = Lua::new_with(libs(), LuaOptions::new())?;
    {
        let globals = lua.globals();
        for name in REMOVED {
            globals.raw_set(*name, Value::Nil)?;
        }
        // Nothing a script prints may reach the reply stream.
        globals.raw_set("print", lua.create_function(|_, _: MultiValue| Ok(()))?)?;
        if let Ok(string) = globals.raw_get::<mlua::Table>("string") {
            string.raw_set("dump", Value::Nil)?;
        }
        globals.raw_set("input", lua.create_string(input)?)?;
    }
    lua.set_memory_limit(HEAP_LIMIT)?;
    install_budget(&lua)?;
    #[cfg(feature = "luau")]
    lua.sandbox(true)?;
    Ok(lua)
}

#[cfg(feature = "luau")]
fn install_budget(lua: &Lua) -> mlua::Result<()> {
    let deadline = Instant::now() + BUDGET;
    lua.set_interrupt(move |_| check(deadline, 1));
    Ok(())
}

#[cfg(all(feature = "lua54", not(feature = "luau")))]
fn install_budget(lua: &Lua) -> mlua::Result<()> {
    let deadline = Instant::now() + BUDGET;
    lua.set_hook(
        HookTriggers::new().every_nth_instruction(1000),
        move |_, _| check(deadline, HOOK_STEP),
    )
}

/// Called from the hook (Lua 5.4) or the interrupt (Luau).
fn check(deadline: Instant, step: u64) -> mlua::Result<VmState> {
    let work = WORK.fetch_add(step, Ordering::Relaxed) + step;
    let over_work = work >= WORK_CAP;
    if over_work || Instant::now() >= deadline {
        let reason = if over_work { "work cap" } else { "time budget" };
        if !SOFT_ONLY.load(Ordering::Relaxed) {
            stop(reason);
        }
        STOPPED.store(1, Ordering::Relaxed);
        return Err(Error::runtime(reason));
    }
    Ok(VmState::Continue)
}

/// The watchdog thread. It ends the run after the budget plus a grace period
/// if the script is still in a place the hook cannot reach.
fn start_watchdog() {
    if SOFT_ONLY.load(Ordering::Relaxed) {
        return;
    }
    let _ = std::thread::Builder::new().stack_size(128 << 10).spawn(|| {
        std::thread::sleep(BUDGET + GRACE);
        stop("time budget (watchdog)");
    });
}

fn text_of(error: &Error) -> String {
    let mut text = error.to_string();
    if let Some(end) = text.char_indices().nth(1000).map(|(i, _)| i) {
        text.truncate(end);
    }
    text
}

fn classify(error: &Error) -> u8 {
    if STOPPED.load(Ordering::Relaxed) != 0 {
        return LIMIT;
    }
    match error {
        Error::MemoryError(_) => LIMIT,
        Error::SyntaxError { .. } => SCRIPT_ERROR,
        other => {
            let text = other.to_string();
            if text.contains("stack overflow")
                || text.contains("not enough memory")
                || text.contains("C stack overflow")
            {
                LIMIT
            } else if text.contains("denied") {
                DENIED
            } else {
                SCRIPT_ERROR
            }
        }
    }
}

fn run(script: &[u8], input: &[u8]) -> (u8, Vec<u8>) {
    let lua = match build(input) {
        Ok(lua) => lua,
        Err(e) => return (INTERNAL, text_of(&e).into_bytes()),
    };
    let chunk = lua
        .load(script)
        .set_name("=script")
        .set_mode(mlua::chunk::ChunkMode::Text);
    let value: Value = match chunk.eval() {
        Ok(v) => v,
        Err(e) => return (classify(&e), text_of(&e).into_bytes()),
    };
    let bytes = match value {
        Value::Nil => Vec::new(),
        Value::Boolean(b) => b.to_string().into_bytes(),
        Value::Integer(i) => i.to_string().into_bytes(),
        Value::Number(n) => if n.fract() == 0.0 && n.abs() < 1e15 {
            format!("{}", n as i64)
        } else {
            format!("{n}")
        }
        .into_bytes(),
        Value::String(s) => s.as_bytes().to_vec(),
        _ => return (SCRIPT_ERROR, b"unsupported return value".to_vec()),
    };
    if bytes.len() > OUT_CAP {
        return (LIMIT, b"output over the cap".to_vec());
    }
    (OK, bytes)
}

fn main() {
    if std::env::args().any(|a| a == "--soft-only") {
        SOFT_ONLY.store(true, Ordering::Relaxed);
    }
    let (script, input) = read_request();
    start_watchdog();
    let (status, out) = run(&script, &input);
    reply(status, &out)
}
