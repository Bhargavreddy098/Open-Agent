//! Standalone harness entry point for the credential backend spike.

use spike_credentials::{counts, format_result, run_all, Status};

fn main() -> std::process::ExitCode {
    let start = std::time::Instant::now();
    let results = run_all();
    for r in &results {
        println!("{}", format_result(r));
    }
    let (p, s, f) = counts(&results);
    println!(
        "SUMMARY pass={p} skip={s} fail={f} total={} elapsed_ms={}",
        results.len(),
        start.elapsed().as_millis()
    );
    if results.iter().any(|r| matches!(r.status, Status::Fail)) {
        std::process::ExitCode::from(2)
    } else {
        std::process::ExitCode::SUCCESS
    }
}
