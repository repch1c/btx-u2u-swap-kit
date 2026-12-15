//! Native runner for differential tests: one JSON request per input line, one answer per line.
use std::io::{BufRead, Write};

fn main() {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { return };
        if writeln!(out, "{}", btx_swap_core_js::call(&line)).is_err() {
            return;
        }
    }
}
