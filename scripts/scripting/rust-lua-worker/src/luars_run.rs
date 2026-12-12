//! `luars`: a register VM with a `sandbox` feature.
//!
//! Requested here: a `SandboxConfig` with an instruction limit, a memory limit
//! and a wall-clock timeout, plus `SafeOption::max_memory_limit`. Observed in
//! the runs (see `docs/scripting/results-pure-rust.md`): the sandbox's runtime
//! limits are installed only by `execute_sandboxed` on an internal state, and
//! this worker runs the chunk through the public `Lua` type, where
//! `with_sandbox` gives the chunk its own environment but no limit stopped a
//! script. Time was bounded by the worker's watchdog, and large allocations
//! were not bounded at all. Its strings are `&str`, so the input is passed as
//! text.

use crate::{HEAP_LIMIT, OK, SCRIPT_ERROR, classify_text, truncate};
use luars::{Lua, LuaApi, LuaValue, SafeOption, SandboxConfig, Stdlib};
use std::time::Duration;

const WORK_CAP: u64 = 10_000_000;

pub fn run(script: &[u8], input: &[u8], budget: Duration) -> (u8, Vec<u8>) {
    let source = String::from_utf8_lossy(script).into_owned();
    let mut vm = Lua::new(SafeOption {
        max_memory_limit: HEAP_LIMIT as isize,
        allow_load_bytecode: false,
        ..SafeOption::default()
    });
    if let Err(e) = vm.open_stdlibs(&[
        Stdlib::Basic,
        Stdlib::Math,
        Stdlib::String,
        Stdlib::Table,
        Stdlib::Utf8,
        Stdlib::Coroutine,
    ]) {
        return (crate::INTERNAL, truncate(format!("{e:?}")));
    }
    let text = String::from_utf8_lossy(input).into_owned();
    let input_value = match vm.global_state_mut().create_string(&text) {
        Ok(v) => v,
        Err(e) => return (crate::INTERNAL, truncate(format!("{e:?}"))),
    };
    let config = SandboxConfig::default()
        .with_stdlib(Stdlib::Coroutine)
        .with_global("input", input_value)
        .with_global("print", LuaValue::nil())
        .with_instruction_limit(WORK_CAP)
        .with_memory_limit(HEAP_LIMIT as isize)
        .with_timeout(budget);
    match vm.load(&source).with_sandbox(&config).eval::<LuaValue>() {
        Ok(value) => {
            let value = &value;
            if value.is_nil() {
                (OK, Vec::new())
            } else if let Some(b) = value.as_bytes() {
                (OK, b.to_vec())
            } else if let Some(i) = value.as_integer_strict() {
                (OK, i.to_string().into_bytes())
            } else if let Some(n) = value.as_float() {
                let t = if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", n as i64)
                } else {
                    format!("{n}")
                };
                (OK, t.into_bytes())
            } else if let Some(b) = value.as_boolean() {
                (OK, b.to_string().into_bytes())
            } else {
                (SCRIPT_ERROR, b"unsupported return value".to_vec())
            }
        }
        Err(e) => {
            let msg = vm.global_state_mut().take_error();
            let text = format!("{e} {msg:?}");
            (classify_text(&text), truncate(text))
        }
    }
}
