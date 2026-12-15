//! Reads one JSON object per line on stdin (`{request, answers, quorum}`), writes one verdict
//! per line. Used by the differential test against the Python reference.
use std::io::{BufRead, Write};

fn main() {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines().map_while(Result::ok) {
        if writeln!(out, "{}", btx_swap_core::json::decide_json(&line)).is_err() {
            return;
        }
    }
}
