//! Writes the golden coverage images from the exact-area reference.
//!
//! `cargo run --release --example vector_bless` draws every corpus case with
//! the reference (never a rasterizer under test) and writes
//! `tests/golden/<case>.pgm`. With `-- --check` it writes nothing and exits 1
//! unless every stored golden is byte for byte what the reference draws.

#[path = "../tests/support/mod.rs"]
mod support;

use std::process::ExitCode;

use support::corpus::cases;
use support::golden;
use support::reference;

fn main() -> ExitCode {
    let check = std::env::args().any(|a| a == "--check");
    let Ok(cases) = cases() else {
        eprintln!("the corpus block size is out of range");
        return ExitCode::FAILURE;
    };
    let mut ok = true;
    for case in cases {
        let image = reference::render(case.size, &case.segments(), case.rule);
        if check {
            let path = golden::dir().join(format!("{}.pgm", case.name));
            let same = std::fs::read(&path).is_ok_and(|b| b == golden::encode(&image));
            println!("{} {}", if same { "same" } else { "DIFFERS" }, case.name);
            ok &= same;
        } else if let Err(e) = golden::write(case.name, &image) {
            eprintln!("{}: {e}", case.name);
            ok = false;
        } else {
            println!("wrote {}", case.name);
        }
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
