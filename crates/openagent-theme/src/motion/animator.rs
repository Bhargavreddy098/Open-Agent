//! Retained animator: identity-keyed tracks driven by one clamped clock.

use std::collections::HashMap;

use super::clock::Clock;
use super::identity::MotionId;
use super::tween::Curve;

/// Distance from the target below which a track is considered settled.
pub const SETTLE_EPSILON: f32 = 0.001;

/// One animated value.
#[derive(Clone, Copy, Debug)]
struct Track {
    from: f32,
    value: f32,
    velocity: f32,
    target: f32,
    curve: Curve,
    elapsed: f32,
    settled: bool,
    touched: bool,
}

impl Track {
    fn resting(value: f32) -> Track {
        Track {
            from: value,
            value,
            velocity: 0.0,
            target: value,
            curve: Curve::tween(0.0, super::easing::EasingPreset::Linear),
            elapsed: 0.0,
            settled: true,
            touched: false,
        }
    }

    fn retarget(&mut self, target: f32, curve: Curve) {
        self.from = self.value;
        self.target = target;
        self.curve = curve;
        self.elapsed = 0.0;
        self.settled =
            (target - self.value).abs() <= SETTLE_EPSILON && self.velocity.abs() <= SETTLE_EPSILON;
        if self.settled {
            self.value = target;
            self.velocity = 0.0;
        }
    }

    fn advance(&mut self, delta: f32) -> bool {
        if self.settled {
            return false;
        }
        self.elapsed += delta;
        let (value, velocity) =
            self.curve
                .sample(self.from, self.target, self.velocity, self.elapsed);
        self.value = value;
        self.velocity = velocity;
        let done =
            (value - self.target).abs() <= SETTLE_EPSILON && velocity.abs() <= SETTLE_EPSILON;
        if done {
            self.value = self.target;
            self.velocity = 0.0;
            self.settled = true;
        }
        !done
    }
}

/// How an exit animation is held before the caller unmounts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitState {
    /// Still animating out.
    Running,
    /// The exit finished, the element may be unmounted.
    Finished,
}

/// Retained, identity-keyed animation state driven by one clamped clock.
#[derive(Debug, Default)]
pub struct Animator {
    tracks: HashMap<MotionId, Track>,
    clock: Clock,
}

impl Animator {
    /// Creates an empty animator.
    pub fn new() -> Animator {
        Animator {
            tracks: HashMap::new(),
            clock: Clock::new(),
        }
    }

    /// Sets a value with no animation and marks the track present.
    pub fn set_immediate(&mut self, id: MotionId, value: f32) {
        let track = self
            .tracks
            .entry(id)
            .or_insert_with(|| Track::resting(value));
        *track = Track {
            touched: true,
            ..Track::resting(value)
        };
    }

    /// Starts or retargets an animation. Position and velocity carry over.
    pub fn animate(&mut self, id: MotionId, target: f32, curve: Curve) {
        if !target.is_finite() {
            return;
        }
        let track = self
            .tracks
            .entry(id)
            .or_insert_with(|| Track::resting(target));
        track.touched = true;
        track.retarget(target, curve);
    }

    /// Starts an animation from an explicit value when the track is new, or
    /// retargets the existing track keeping its position and velocity.
    pub fn animate_from(&mut self, id: MotionId, from: f32, target: f32, curve: Curve) {
        if !target.is_finite() || !from.is_finite() {
            return;
        }
        let track = self
            .tracks
            .entry(id)
            .or_insert_with(|| Track::resting(from));
        track.touched = true;
        track.retarget(target, curve);
    }

    /// Marks a track as still owned this frame without changing it.
    ///
    /// A hidden element calls this so its track survives the sweep.
    pub fn hold(&mut self, id: MotionId) {
        if let Some(track) = self.tracks.get_mut(&id) {
            track.touched = true;
        }
    }

    /// Drops a track immediately. Used when a session closes or a view is destroyed.
    pub fn cancel(&mut self, id: MotionId) {
        self.tracks.remove(&id);
    }

    /// Whether the track is still moving.
    pub fn is_active(&self, id: MotionId) -> bool {
        self.tracks.get(&id).is_some_and(|track| !track.settled)
    }

    /// Whether an exit animation has finished, or the track is absent.
    pub fn exit_state(&self, id: MotionId) -> ExitState {
        match self.tracks.get(&id) {
            Some(track) if !track.settled => ExitState::Running,
            _ => ExitState::Finished,
        }
    }

    /// The current value of a track.
    pub fn value(&self, id: MotionId) -> Option<f32> {
        self.tracks.get(&id).map(|track| track.value)
    }

    /// Advances every track to `now_seconds`, honouring the clamped clock.
    ///
    /// Returns `true` when at least one track was moving, which is the signal
    /// to keep scheduling frames. Once it returns `false` the caller stops.
    pub fn tick(&mut self, now_seconds: f64) -> bool {
        let delta = self.clock.tick(now_seconds);
        if delta <= 0.0 {
            return self.any_active();
        }
        let mut active = false;
        for track in self.tracks.values_mut() {
            if track.advance(delta) {
                active = true;
            }
        }
        active
    }

    /// Whether any track is unsettled.
    pub fn any_active(&self) -> bool {
        self.tracks.values().any(|track| !track.settled)
    }

    /// Drops settled tracks that nothing touched this frame and clears the touch marks.
    ///
    /// Unsettled tracks stay: hiding an element mid-animation still lets it
    /// settle, and an exit in progress is kept alive until it completes.
    pub fn sweep(&mut self) {
        self.tracks.retain(|_, track| {
            let keep = !track.settled || track.touched;
            track.touched = false;
            keep
        });
    }

    /// Number of live tracks.
    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    /// Whether the animator holds no tracks.
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    /// Bytes of track storage, a measured lower bound on memory held.
    pub fn estimated_bytes(&self) -> usize {
        let entry = std::mem::size_of::<(MotionId, Track)>();
        self.tracks.len() * entry + self.tracks.capacity() * std::mem::size_of::<usize>()
    }

    /// Capacity of the backing map, used to assert steady-state allocation.
    pub fn capacity(&self) -> usize {
        self.tracks.capacity()
    }

    /// Clamped elapsed time the clock has advanced.
    pub fn elapsed(&self) -> f64 {
        self.clock.elapsed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::identity::{MotionProperty, OwnerId};
    use crate::motion::presets::{Preset, SNAP};
    use crate::motion::spring::Spring;

    fn id(element: u64) -> MotionId {
        MotionId::new(OwnerId::WINDOW, element, MotionProperty::Opacity)
    }

    fn spring_curve() -> Curve {
        Curve::Spring(Spring::new(SNAP.enter.duration, SNAP.enter.bounce))
    }

    #[test]
    fn an_animated_track_converges_and_reports_idle() -> Result<(), &'static str> {
        let mut animator = Animator::new();
        animator.animate_from(id(1), 0.0, 1.0, spring_curve());
        let mut now = 0.0;
        let mut frames = 0;
        loop {
            now += 1.0 / 60.0;
            frames += 1;
            if !animator.tick(now) {
                break;
            }
            assert!(frames < 600, "spring never settled");
        }
        assert!(frames > 1, "animation should take more than one frame");
        let settled = animator.value(id(1)).ok_or("missing settled track")?;
        assert!((settled - 1.0).abs() < 1e-3);
        assert!(!animator.any_active());
        Ok(())
    }

    #[test]
    fn retargeting_keeps_position_and_velocity_continuous() -> Result<(), &'static str> {
        let mut animator = Animator::new();
        animator.animate_from(
            id(1),
            0.0,
            1.0,
            Curve::tween(0.5, crate::motion::easing::EasingPreset::Standard),
        );
        let mut now = 0.0;
        for _ in 0..10 {
            now += 1.0 / 60.0;
            animator.tick(now);
        }
        let before = animator
            .value(id(1))
            .ok_or("missing track before retarget")?;
        animator.animate(
            id(1),
            0.0,
            Curve::tween(0.5, crate::motion::easing::EasingPreset::Standard),
        );
        let after = animator
            .value(id(1))
            .ok_or("missing track after retarget")?;
        assert!((after - before).abs() < 1e-4, "position jumped on retarget");
        Ok(())
    }

    #[test]
    fn cancellation_removes_the_track() {
        let mut animator = Animator::new();
        animator.animate_from(id(1), 0.0, 1.0, spring_curve());
        assert_eq!(animator.len(), 1);
        animator.cancel(id(1));
        assert_eq!(animator.len(), 0);
        assert!(animator.value(id(1)).is_none());
    }

    #[test]
    fn identity_isolates_owners_elements_and_properties() -> Result<(), &'static str> {
        let mut animator = Animator::new();
        let a = MotionId::new(OwnerId::SIDEBAR, 1, MotionProperty::Width);
        let b = MotionId::new(OwnerId::INSPECTOR, 1, MotionProperty::Width);
        let c = MotionId::new(OwnerId::SIDEBAR, 1, MotionProperty::Height);
        animator.animate_from(a, 0.0, 100.0, spring_curve());
        animator.animate_from(b, 0.0, 200.0, spring_curve());
        animator.animate_from(c, 0.0, 300.0, spring_curve());
        assert_eq!(animator.len(), 3);
        let mut now = 0.0;
        for _ in 0..600 {
            now += 1.0 / 60.0;
            animator.tick(now);
        }
        assert!((animator.value(a).ok_or("missing track a")? - 100.0).abs() < 1e-2);
        assert!((animator.value(b).ok_or("missing track b")? - 200.0).abs() < 1e-2);
        assert!((animator.value(c).ok_or("missing track c")? - 300.0).abs() < 1e-2);
        Ok(())
    }

    #[test]
    fn a_settled_untouched_track_is_swept_and_a_held_one_survives() {
        let mut animator = Animator::new();
        animator.set_immediate(id(1), 1.0);
        animator.set_immediate(id(2), 1.0);
        animator.sweep();
        animator.hold(id(2));
        animator.sweep();
        assert_eq!(animator.len(), 1);
        assert!(animator.value(id(1)).is_none());
        assert!(animator.value(id(2)).is_some());
    }

    #[test]
    fn an_exit_in_progress_survives_the_sweep_until_it_settles() {
        let mut animator = Animator::new();
        animator.animate_from(id(1), 1.0, 0.0, spring_curve());
        let mut now = 0.0;
        animator.tick(now);
        now += 1.0 / 60.0;
        animator.tick(now);
        animator.sweep();
        assert_eq!(animator.len(), 1, "exit dropped mid-flight");
        assert_eq!(animator.exit_state(id(1)), ExitState::Running);
        for _ in 0..600 {
            now += 1.0 / 60.0;
            animator.tick(now);
        }
        assert_eq!(animator.exit_state(id(1)), ExitState::Finished);
        animator.sweep();
        assert_eq!(animator.len(), 0);
    }

    #[test]
    fn a_hidden_element_keeps_its_track() {
        let mut animator = Animator::new();
        animator.animate_from(id(1), 0.0, 1.0, spring_curve());
        animator.sweep();
        animator.hold(id(1));
        animator.sweep();
        assert_eq!(animator.len(), 1);
    }

    #[test]
    fn a_large_delta_clamps_instead_of_jumping() {
        let mut animator = Animator::new();
        animator.animate_from(id(1), 0.0, 1.0, spring_curve());
        animator.tick(0.0);
        // A five second stall advances by the clamped delta only.
        let active = animator.tick(5.0);
        assert!(active, "clamped frame must not settle a spring");
        assert!((animator.elapsed() - 0.1).abs() < 1e-9);
    }

    #[test]
    fn steady_state_ticks_do_not_grow_storage() {
        let mut animator = Animator::new();
        for element in 0..64 {
            animator.animate_from(id(element), 0.0, 1.0, spring_curve());
        }
        let mut now = 0.0;
        for _ in 0..5 {
            now += 1.0 / 60.0;
            animator.tick(now);
        }
        let capacity = animator.capacity();
        let bytes = animator.estimated_bytes();
        for _ in 0..500 {
            now += 1.0 / 60.0;
            animator.tick(now);
        }
        assert_eq!(
            animator.capacity(),
            capacity,
            "map reallocated during ticks"
        );
        assert_eq!(
            animator.estimated_bytes(),
            bytes,
            "storage grew during ticks"
        );
    }

    #[test]
    fn memory_per_track_stays_under_the_budget() {
        let mut animator = Animator::new();
        for element in 0..1000 {
            animator.animate_from(id(element), 0.0, 1.0, spring_curve());
        }
        let per_track = animator.estimated_bytes() / 1000;
        assert!(
            per_track < 200,
            "measured {per_track} bytes per track, budget is 200"
        );
    }

    #[test]
    fn every_preset_converges() {
        for preset in Preset::ALL {
            let mut animator = Animator::new();
            animator.animate_from(id(1), 0.0, 1.0, Curve::Spring(preset.enter()));
            let mut now = 0.0;
            let mut frames = 0;
            loop {
                now += 1.0 / 60.0;
                frames += 1;
                if !animator.tick(now) {
                    break;
                }
                assert!(frames < 2000, "{} never settled", preset.name());
            }
        }
    }
}
