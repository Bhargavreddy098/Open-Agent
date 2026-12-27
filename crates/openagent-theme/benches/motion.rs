//! Motion engine benchmark: track scaling, per-tick cost and memory.
//!
//! Run with:
//!   cargo bench -j 1 -p openagent-theme --bench motion
//!
//! Prints measured numbers. Nothing here is a pass/fail gate; the numbers are
//! the evidence.

use std::time::Instant;

use openagent_theme::motion::{
    Animator, Curve, MotionId, MotionProperty, OwnerId, Preset, SETTLE, Spring,
};

fn id(index: u64) -> MotionId {
    MotionId::new(OwnerId::WINDOW, index, MotionProperty::Opacity)
}

fn spring_curve() -> Curve {
    Curve::Spring(Spring::new(SETTLE.enter.duration, SETTLE.enter.bounce))
}

fn run(tracks: u64, ticks: usize) {
    let mut animator = Animator::new();
    for index in 0..tracks {
        animator.animate_from(id(index), 0.0, 1.0, spring_curve());
    }
    let bytes = animator.estimated_bytes();
    #[allow(clippy::cast_possible_truncation)]
    let bytes_per_track = bytes / tracks.max(1) as usize;
    let mut now = 0.0_f64;
    let start = Instant::now();
    for _ in 0..ticks {
        now += 1.0 / 60.0;
        animator.tick(now);
    }
    let elapsed = start.elapsed();
    let per_tick_ns = elapsed.as_nanos() / ticks as u128;
    let per_track_ns = per_tick_ns / u128::from(tracks.max(1));
    println!(
        "tracks={tracks:>5}  ticks={ticks}  per_tick={per_tick_ns:>9} ns  per_track={per_track_ns:>6} ns  bytes={bytes:>6}  bytes_per_track={bytes_per_track:>4}",
    );
}

fn settle_frames(preset: Preset) -> usize {
    let mut animator = Animator::new();
    animator.animate_from(id(0), 0.0, 1.0, Curve::Spring(preset.enter()));
    let mut now = 0.0_f64;
    for frame in 1..=4000 {
        now += 1.0 / 60.0;
        if !animator.tick(now) {
            return frame;
        }
    }
    4000
}

fn main() {
    println!("motion engine benchmark");
    println!("ticks are 1/60 s apart; per_track is the cost of advancing one track per tick");
    println!();

    for tracks in [1_u64, 100, 1000] {
        run(tracks, 2_000);
    }

    println!();
    println!("steady-state per-tick cost after settling (1000 tracks, 2000 ticks)");
    let mut animator = Animator::new();
    for index in 0..1000 {
        animator.animate_from(id(index), 0.0, 1.0, spring_curve());
    }
    let mut now = 0.0_f64;
    for _ in 0..600 {
        now += 1.0 / 60.0;
        animator.tick(now);
    }
    let capacity_before = animator.capacity();
    let start = Instant::now();
    for _ in 0..2_000 {
        now += 1.0 / 60.0;
        animator.tick(now);
    }
    let settled = start.elapsed();
    println!(
        "settled per_tick={} ns  capacity_stable={}",
        settled.as_nanos() / 2_000,
        animator.capacity() == capacity_before
    );

    println!();
    println!("frames to settle at 60 Hz");
    for preset in Preset::ALL {
        let frames = settle_frames(preset);
        #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
        let settle_ms = frames as f32 / 60.0 * 1000.0;
        println!(
            "{:<8} duration={:>5.0} ms  frames={frames:>4}  settle={settle_ms:>6.0} ms",
            preset.name(),
            preset.enter().duration * 1000.0
        );
    }
}
