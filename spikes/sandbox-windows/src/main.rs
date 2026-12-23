//! Standalone probe binary for the Windows sandbox feasibility spike.
//!
//! Exits with code 2 if any sandbox escape is observed (a write/read/network
//! action that was expected to be blocked succeeded).

use spike_sandbox_windows::{counts, format_probe, run_probes};

fn main() -> std::process::ExitCode {
    let start = std::time::Instant::now();
    let probes = run_probes();
    for p in &probes {
        println!("{}", format_probe(p));
    }
    let (go, nogo, inc, skip) = counts(&probes);
    let escapes = probes.iter().filter(|p| p.unsafe_escape).count();
    println!(
        "SUMMARY go={go} no_go={nogo} inconclusive={inc} skip={skip} escapes={escapes} total={} elapsed_ms={}",
        probes.len(),
        start.elapsed().as_millis()
    );
    if escapes > 0 {
        std::process::ExitCode::from(2)
    } else {
        std::process::ExitCode::SUCCESS
    }
}
