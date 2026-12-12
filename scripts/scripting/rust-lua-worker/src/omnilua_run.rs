//! `omnilua`: a pure-Rust Lua 5.4. The sandbox gives an instruction budget and a
//! memory budget, checked every `check_interval` instructions. There is no
//! wall-clock timeout in the API, so time is bounded by the instruction budget
//! and, past that, by the worker's watchdog thread. The standard libraries are
//! picked by Cargo feature: only `coroutine` and `utf8` are on here, so `io`,
//! `os`, `package` and `debug` are not compiled in.

use crate::{HEAP_LIMIT, OK, SCRIPT_ERROR, classify_text, truncate};
use omnilua::{Lua, SandboxConfig, Value};
use std::time::Duration;

const WORK_CAP: u64 = 10_000_000;

const REMOVED: &[&[u8]] = &[
    b"dofile",
    b"loadfile",
    b"load",
    b"loadstring",
    b"require",
    b"package",
    b"io",
    b"debug",
    b"os",
    b"collectgarbage",
    b"module",
    b"newproxy",
    b"gcinfo",
    b"string.dump",
    b"print",
];

pub fn run(script: &[u8], input: &[u8], _budget: Duration) -> (u8, Vec<u8>) {
    let config = SandboxConfig {
        instruction_limit: Some(WORK_CAP),
        memory_limit_bytes: Some(HEAP_LIMIT),
        check_interval: 1000,
        remove_globals: REMOVED.iter().map(|s| s.to_vec()).collect(),
    };
    let (lua, _sandbox) = match Lua::sandboxed(config) {
        Ok(pair) => pair,
        Err(e) => return (crate::INTERNAL, truncate(e.to_string())),
    };
    let set = lua
        .create_string(input)
        .and_then(|s| lua.globals().set("input", s));
    if let Err(e) = set {
        return (crate::INTERNAL, truncate(e.to_string()));
    }
    match lua.load(script).eval::<Value>() {
        Ok(value) => match value {
            Value::Nil => (OK, Vec::new()),
            Value::Boolean(b) => (OK, b.to_string().into_bytes()),
            Value::Integer(i) => (OK, i.to_string().into_bytes()),
            Value::Number(n) => {
                let t = if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", n as i64)
                } else {
                    format!("{n}")
                };
                (OK, t.into_bytes())
            }
            Value::String(s) => match s.as_bytes() {
                Ok(bytes) => (OK, bytes),
                Err(e) => (crate::INTERNAL, truncate(e.to_string())),
            },
            _ => (SCRIPT_ERROR, b"unsupported return value".to_vec()),
        },
        Err(e) => {
            let text = e.to_string();
            (classify_text(&text), truncate(text))
        }
    }
}
