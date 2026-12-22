//! Standalone harness entry point for the filesystem containment spike.
//! Exit code 0 when no case FAILs (SKIP and GAP are printed explicitly).

use spike_fs_containment::{counts, format_result, run_all, Status};

fn main() -> std::process::ExitCode {
    let start = std::time::Instant::now();
    let results = run_all();
    for r in &results {
        println!("{}", format_result(r));
    }
    let (p, s, g, f) = counts(&results);
    println!(
        "SUMMARY pass={p} skip={s} gap={g} fail={f} total={} elapsed_ms={}",
        results.len(),
        start.elapsed().as_millis()
    );
    let any_fail = results.iter().any(|r| matches!(r.status, Status::Fail));
    if any_fail {
        std::process::ExitCode::from(2)
    } else {
        std::process::ExitCode::SUCCESS
    }
}
