//! Standalone harness entry point for the terminal emulator spike.

use spike_terminal_emulator::{counts, format_check, run_matrix};

fn main() {
    let start = std::time::Instant::now();
    let checks = run_matrix();
    for c in &checks {
        println!("{}", format_check(c));
    }
    let (s, p, m) = counts(&checks);
    println!(
        "SUMMARY supported={s} partial={p} missing={m} total={} elapsed_ms={}",
        checks.len(),
        start.elapsed().as_millis()
    );
}
