//! `lunita`: a stackless VM. The host runs the script in steps, each with a
//! fixed amount of fuel, and checks the clock and the work cap between steps,
//! so nothing a script does (a `pcall` loop, a coroutine, a long library call)
//! can delay the stop by more than one step. Memory and string length are
//! limited by the library, with an error Lua cannot catch.

use crate::{DENIED, HEAP_LIMIT, INTERNAL, LIMIT, OK, SCRIPT_ERROR, classify_text, truncate};
use lunita::{Callback, CallbackReturn, Closure, Executor, Fuel, Limits, Lua, Value};
use std::time::{Duration, Instant};

/// Fuel for one step: about this many VM instructions.
const STEP_FUEL: i32 = 1000;
/// The most fuel a script may use in all: the work cap.
const WORK_CAP: u64 = 10_000_000;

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
];

pub fn run(script: &[u8], input: &[u8], budget: Duration) -> (u8, Vec<u8>) {
    let deadline = Instant::now() + budget;
    let mut lua = Lua::with_hash_seed(0x5eed_5eed_5eed_5eed);
    lua.set_limits(Limits {
        memory: Some(HEAP_LIMIT),
        string_len: Some(1 << 20),
    });
    if let Err(e) = lua.load_core() {
        return (INTERNAL, truncate(e.to_string()));
    }
    let input = input.to_vec();
    let started = lua.try_enter(|ctx| {
        let globals = ctx.globals();
        for name in REMOVED {
            globals.set(ctx, *name, Value::Nil)?;
        }
        let print = Callback::from_fn(&ctx, |_, _, mut stack| {
            stack.clear();
            Ok(CallbackReturn::Return)
        });
        globals.set(ctx, "print", print)?;
        globals.set(ctx, "input", ctx.intern(&input))?;
        let closure = Closure::load(ctx, Some("script"), script)?;
        Ok(ctx.stash(Executor::start(ctx, closure.into(), ())))
    });
    let executor = match started {
        Ok(e) => e,
        Err(e) => return (classify_text(&e.to_string()), truncate(e.to_string())),
    };
    let mut used: u64 = 0;
    loop {
        let mut fuel = Fuel::with(STEP_FUEL);
        let done = lua.enter(|ctx| ctx.fetch(&executor).step(ctx, &mut fuel));
        match done {
            Ok(true) => break,
            Ok(false) => {}
            Err(e) => return (INTERNAL, truncate(format!("{e:?}"))),
        }
        used += (STEP_FUEL - fuel.remaining()).max(1) as u64;
        if used >= WORK_CAP {
            return (LIMIT, b"work cap".to_vec());
        }
        if Instant::now() >= deadline {
            return (LIMIT, b"time budget".to_vec());
        }
    }
    let result = lua.try_enter(|ctx| {
        let value: Value = ctx.fetch(&executor).take_result::<Value>(ctx)??;
        Ok(match value {
            Value::Nil => Some(Vec::new()),
            Value::Boolean(b) => Some(b.to_string().into_bytes()),
            Value::Integer(i) => Some(i.to_string().into_bytes()),
            Value::Number(n) => Some(
                if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", n as i64)
                } else {
                    format!("{n}")
                }
                .into_bytes(),
            ),
            Value::String(s) => Some(s.as_bytes().to_vec()),
            _ => None,
        })
    });
    match result {
        Ok(Some(bytes)) => (OK, bytes),
        Ok(None) => (SCRIPT_ERROR, b"unsupported return value".to_vec()),
        Err(e) => {
            let text = e.to_string();
            let status = classify_text(&text);
            let _ = DENIED;
            (status, truncate(text))
        }
    }
}
