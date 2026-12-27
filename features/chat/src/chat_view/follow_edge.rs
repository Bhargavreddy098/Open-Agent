//! Retained follow-edge scroll controller for the chat transcript.
//!
//! Wraps [`openagent_theme::motion::Animator`] with a stable [`OwnerId::CHAT`]
//! identity so streaming growth smoothly tracks the bottom edge, rapid target
//! updates preserve position and velocity, reduced-motion preferences snap
//! immediately with zero animation frames, and settled tracks are reclaimed.

use gpui_kit::{ScrollHandle, Window, point, px};
use openagent_theme::motion::{
    Animator, Curve, MotionId, MotionKind, MotionProperty, OwnerId, Preset, ReducedAction,
    SETTLE_EPSILON, active_action,
};

/// Stable element identity for the chat transcript follow-edge offset track.
pub(super) const FOLLOW_EDGE_ELEMENT_ID: u64 = 0x0046_4F4C_4C4F_5701;

/// Canonical [`MotionId`] for the transcript follow-edge vertical offset.
pub(super) const FOLLOW_EDGE_ID: MotionId = MotionId::new(
    OwnerId::CHAT,
    FOLLOW_EDGE_ELEMENT_ID,
    MotionProperty::OffsetY,
);

/// Default logical-pixel slack within which the transcript is considered pinned
/// to the bottom edge.
pub(super) const STICKY_BOTTOM_THRESHOLD_PX: f32 = 24.0;

/// Whether follow-edge tracking should engage for a target update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FollowDisposition {
    /// Auto-scroll is enabled and the user is pinned near the bottom edge.
    Follow,
    /// Auto-scroll is disabled or the user has scrolled away; cancel tracking.
    Hold,
}

/// Retained, identity-keyed follow-edge controller owned by `ChatWorkspaceView`.
///
/// The core state machine is pure and operates on GPUI vertical scroll offsets
/// (`<= 0.0`, where `0.0` is the top and `-max_offset.y` is the bottom) so all
/// transitions, retargets, reduced-motion snaps, cancellations, and idle sweeps
/// can be verified without a window.
#[derive(Debug)]
pub(super) struct FollowEdgeController {
    animator: Animator,
    id: MotionId,
    preset: Preset,
    sticky_threshold: f32,
    target: Option<f32>,
    pending_immediate: Option<f32>,
    last_value: Option<f32>,
}

impl Default for FollowEdgeController {
    fn default() -> Self {
        Self::new()
    }
}

impl FollowEdgeController {
    /// Creates an idle follow-edge controller using [`Preset::Settle`].
    ///
    /// `Preset::Settle` is critically damped (`bounce = 0.0`, `duration = 0.3s`),
    /// so it tracks streaming growth smoothly without overshooting past the
    /// bottom scroll edge.
    #[must_use]
    pub(super) fn new() -> Self {
        Self::with_preset(Preset::Settle)
    }

    /// Creates an idle follow-edge controller with an explicit audited [`Preset`].
    #[must_use]
    pub(super) fn with_preset(preset: Preset) -> Self {
        Self {
            animator: Animator::new(),
            id: FOLLOW_EDGE_ID,
            preset,
            sticky_threshold: STICKY_BOTTOM_THRESHOLD_PX,
            target: None,
            pending_immediate: None,
            last_value: None,
        }
    }

    /// Returns the bottommost valid GPUI scroll offset for `max_offset_y`.
    #[must_use]
    pub(super) fn target_for_max_offset(max_offset_y: f32) -> f32 {
        if !max_offset_y.is_finite() {
            return 0.0;
        }
        -max_offset_y.max(0.0)
    }

    /// Returns `true` when `current_y` lies within `threshold_px` of the bottom
    /// edge implied by `max_offset_y`.
    #[must_use]
    pub(super) fn is_near_bottom(current_y: f32, max_offset_y: f32, threshold_px: f32) -> bool {
        if !current_y.is_finite() || !max_offset_y.is_finite() {
            return false;
        }
        let target_y = Self::target_for_max_offset(max_offset_y);
        let slack = if threshold_px.is_finite() {
            threshold_px.max(0.0)
        } else {
            0.0
        };
        (current_y - target_y).abs() <= slack
    }

    /// Returns `true` when the user has scrolled away from the bottom edge.
    ///
    /// While an animation is actively following streaming output, compares
    /// against the current animated offset rather than the newly grown
    /// `max_offset_y` so incoming content does not falsely disengage follow-edge.
    #[must_use]
    pub(super) fn user_scrolled_away(&self, current_y: f32, max_offset_y: f32) -> bool {
        if !current_y.is_finite() || !max_offset_y.is_finite() {
            return false;
        }
        if self.is_active()
            && let Some(expected_y) = self.current_value()
        {
            return current_y > expected_y + self.sticky_threshold;
        }
        !Self::is_near_bottom(current_y, max_offset_y, self.sticky_threshold)
    }

    /// Updates or retargets the desired follow-edge vertical offset.
    ///
    /// Consults [`active_action`] for [`MotionKind::Layout`]. In `Full` motion
    /// mode, starts or retargets the retained spring track while preserving
    /// current position and velocity. In `Reduced` or `Off` mode
    /// ([`ReducedAction::Immediate`]), queues an immediate snap with zero
    /// interpolation and returns `false` so no extra animation frame is needed.
    ///
    /// Returns `true` when a spring frame should be scheduled.
    pub(super) fn update_target(
        &mut self,
        current_y: f32,
        target_y: f32,
        follow: FollowDisposition,
        now_seconds: f64,
    ) -> bool {
        self.update_target_for_action(
            current_y,
            target_y,
            follow,
            now_seconds,
            active_action(MotionKind::Layout),
        )
    }

    /// Pure variant of [`Self::update_target`] taking an explicit
    /// [`openagent_protocol::MotionPreference`] for deterministic unit testing.
    #[cfg(test)]
    pub(super) fn update_target_with_preference(
        &mut self,
        current_y: f32,
        target_y: f32,
        follow: FollowDisposition,
        now_seconds: f64,
        preference: openagent_protocol::MotionPreference,
    ) -> bool {
        self.update_target_for_action(
            current_y,
            target_y,
            follow,
            now_seconds,
            openagent_theme::motion::policy(MotionKind::Layout, preference),
        )
    }

    fn update_target_for_action(
        &mut self,
        current_y: f32,
        target_y: f32,
        follow: FollowDisposition,
        now_seconds: f64,
        action: ReducedAction,
    ) -> bool {
        if !current_y.is_finite() || !target_y.is_finite() || !now_seconds.is_finite() {
            return false;
        }
        if follow == FollowDisposition::Hold {
            self.cancel();
            return false;
        }

        if matches!(
            action,
            ReducedAction::Immediate | ReducedAction::OpacityFade
        ) {
            self.animator.cancel(self.id);
            self.target = Some(target_y);
            self.last_value = Some(target_y);
            self.pending_immediate = Some(target_y);
            return false;
        }

        let already_active = self.animator.is_active(self.id);
        let anchor_y = if already_active {
            self.animator.value(self.id).unwrap_or(current_y)
        } else {
            current_y
        };
        if !already_active && (target_y - anchor_y).abs() <= SETTLE_EPSILON {
            self.pending_immediate = None;
            self.target = Some(target_y);
            self.last_value = Some(target_y);
            return false;
        }

        // Prime the clamped clock when transitioning from idle to active so the
        // first real frame advances by its true delta rather than MAX_DELTA.
        if !already_active {
            let _ = self.animator.tick(now_seconds);
        }

        self.pending_immediate = None;
        self.target = Some(target_y);
        self.animator.animate_from(
            self.id,
            current_y,
            target_y,
            Curve::Spring(self.preset.enter()),
        );
        self.last_value = self.animator.value(self.id);
        self.animator.is_active(self.id)
    }

    /// Advances the follow-edge track to `now_seconds`.
    ///
    /// Returns `(next_offset, needs_frame)`:
    /// - When a reduced-motion snap is pending, returns `(Some(target), false)`
    ///   once and clears the pending snap.
    /// - While a spring track is active, returns `(Some(value), active)` and
    ///   clears per-frame touch flags safely so a single [`Self::sweep`] call
    ///   after settling drops the track.
    /// - When idle, returns `(None, false)`.
    pub(super) fn tick(&mut self, now_seconds: f64) -> (Option<f32>, bool) {
        if let Some(snapped) = self.pending_immediate.take() {
            self.last_value = Some(snapped);
            return (Some(snapped), false);
        }

        if !self.animator.is_active(self.id) {
            return (None, false);
        }

        let active = self.animator.tick(now_seconds);
        let value = self.animator.value(self.id);
        if let Some(v) = value {
            self.last_value = Some(v);
        }
        // Clear the initial touch mark once an active animation is ticking so
        // it stays alive while unsettled and is reclaimed on the first sweep
        // after it settles.
        self.animator.sweep();
        (value, active)
    }

    /// Applies the current follow-edge step to `scroll` and requests another
    /// animation frame only while the track remains active.
    ///
    /// Returns `true` when another frame was requested.
    pub(super) fn drive_scroll(
        &mut self,
        scroll: &ScrollHandle,
        window: &Window,
        now_seconds: f64,
    ) -> bool {
        let (next_y, needs_frame) = self.tick(now_seconds);
        if let Some(y) = next_y {
            let current = scroll.offset();
            let min_y = Self::target_for_max_offset(scroll.max_offset().y.as_f32());
            let clamped_y = y.clamp(min_y, 0.0);
            scroll.set_offset(point(current.x, px(clamped_y)));
        }
        if needs_frame {
            window.request_animation_frame();
        } else {
            self.sweep();
        }
        needs_frame
    }

    /// Immediately drops the active follow-edge track and clears pending state.
    ///
    /// Intended for session switches, user scroll-up disengagement, and view
    /// teardown.
    pub(super) fn cancel(&mut self) {
        self.animator.cancel(self.id);
        self.target = None;
        self.pending_immediate = None;
        self.last_value = None;
    }

    /// Reclaims settled untouched tracks so memory stays bounded while idle.
    pub(super) fn sweep(&mut self) {
        self.animator.sweep();
    }

    /// Returns `true` while the follow-edge track is actively animating.
    #[must_use]
    pub(super) fn is_active(&self) -> bool {
        self.animator.is_active(self.id)
    }

    /// Returns the current live track offset, or the most recently snapped or
    /// settled value if the track has already been swept.
    #[must_use]
    pub(super) fn current_value(&self) -> Option<f32> {
        self.animator.value(self.id).or(self.last_value)
    }

    /// Returns the current target offset when following is engaged.
    #[cfg(test)]
    #[must_use]
    pub(super) const fn target_value(&self) -> Option<f32> {
        self.target
    }

    /// Returns the number of live tracks held by the underlying [`Animator`].
    #[cfg(test)]
    #[must_use]
    pub(super) fn track_count(&self) -> usize {
        self.animator.len()
    }

    /// Returns a measured lower bound on bytes held by the underlying [`Animator`].
    #[cfg(test)]
    #[must_use]
    pub(super) fn estimated_bytes(&self) -> usize {
        self.animator.estimated_bytes()
    }

    /// Returns the stable [`MotionId`] used by this controller.
    #[cfg(test)]
    #[must_use]
    pub(super) const fn id(&self) -> MotionId {
        self.id
    }

    /// Returns the audited [`Preset`] driving follow-edge springs.
    #[cfg(test)]
    #[must_use]
    pub(super) const fn preset(&self) -> Preset {
        self.preset
    }

    /// Returns the sticky-bottom threshold in logical pixels.
    #[cfg(test)]
    #[must_use]
    pub(super) const fn sticky_threshold(&self) -> f32 {
        self.sticky_threshold
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openagent_protocol::MotionPreference;
    use openagent_theme::motion::{MAX_DELTA, set_motion_preference};
    use std::sync::Mutex;

    static TEST_PREF_LOCK: Mutex<()> = Mutex::new(());

    struct PrefGuard;

    impl PrefGuard {
        fn set(pref: MotionPreference) -> (Self, std::sync::MutexGuard<'static, ()>) {
            let guard = TEST_PREF_LOCK
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            set_motion_preference(pref);
            (Self, guard)
        }
    }

    impl Drop for PrefGuard {
        fn drop(&mut self) {
            set_motion_preference(MotionPreference::Full);
        }
    }

    #[test]
    fn uses_chat_owner_offset_y_and_critically_damped_preset() {
        let ctrl = FollowEdgeController::new();
        assert_eq!(ctrl.id().owner, OwnerId::CHAT);
        assert_eq!(ctrl.id().property, MotionProperty::OffsetY);
        assert_eq!(ctrl.preset(), Preset::Settle);
        assert_eq!(ctrl.preset().enter().bounce, 0.0);
        assert!(!ctrl.is_active());
        assert_eq!(ctrl.track_count(), 0);
        assert_eq!(ctrl.sticky_threshold(), STICKY_BOTTOM_THRESHOLD_PX);
    }

    #[test]
    fn converges_smoothly_stops_requesting_frames_and_sweeps_to_zero() {
        let mut ctrl = FollowEdgeController::new();
        let start_active = ctrl.update_target_with_preference(
            0.0,
            -240.0,
            FollowDisposition::Follow,
            0.0,
            MotionPreference::Full,
        );
        assert!(start_active);
        assert!(ctrl.is_active());
        assert_eq!(ctrl.track_count(), 1);
        assert_eq!(ctrl.target_value(), Some(-240.0));

        let mut now = 0.0;
        let mut frames = 0usize;
        let mut peak_overshoot = 0.0_f32;
        loop {
            now += 1.0 / 60.0;
            frames += 1;
            let (value, needs_frame) = ctrl.tick(now);
            if let Some(v) = value {
                peak_overshoot = peak_overshoot.max(-240.0 - v);
            }
            if !needs_frame {
                break;
            }
            assert!(frames < 600, "follow-edge spring never settled");
        }

        assert!(frames > 1);
        assert!(peak_overshoot <= SETTLE_EPSILON);
        assert!(!ctrl.is_active());
        assert_eq!(ctrl.current_value(), Some(-240.0));
        // Once settled, ticking returns idle with no frames scheduled.
        assert_eq!(ctrl.tick(now + 1.0), (None, false));

        ctrl.sweep();
        assert_eq!(ctrl.track_count(), 0);
    }

    #[test]
    fn rapid_retargeting_preserves_position_and_converges_to_latest_target() {
        let mut ctrl = FollowEdgeController::new();
        ctrl.update_target_with_preference(
            0.0,
            -120.0,
            FollowDisposition::Follow,
            0.0,
            MotionPreference::Full,
        );

        let mut now = 0.0;
        let mut before = 0.0;
        for _ in 0..5 {
            now += 1.0 / 60.0;
            if let (Some(v), _) = ctrl.tick(now) {
                before = v;
            }
        }
        assert!(before < -5.0 && before > -115.0);

        // New streaming chunk pushes target deeper while mid-flight.
        let active = ctrl.update_target_with_preference(
            before,
            -360.0,
            FollowDisposition::Follow,
            now,
            MotionPreference::Full,
        );
        assert!(active);
        let after = ctrl.current_value().unwrap_or(f32::NAN);
        assert!((after - before).abs() < 1e-4);
        assert_eq!(ctrl.target_value(), Some(-360.0));

        for _ in 0..600 {
            now += 1.0 / 60.0;
            if !ctrl.tick(now).1 {
                break;
            }
        }
        assert!(!ctrl.is_active());
        assert_eq!(ctrl.current_value(), Some(-360.0));
    }

    #[test]
    fn large_frame_delta_clamps_instead_of_snapping() {
        let mut ctrl = FollowEdgeController::new();
        ctrl.update_target_with_preference(
            0.0,
            -500.0,
            FollowDisposition::Follow,
            1.0,
            MotionPreference::Full,
        );
        // Simulate a 5-second background stall: clock clamps to MAX_DELTA (0.1s).
        let (value, needs_frame) = ctrl.tick(1.0 + 5.0);
        assert!(needs_frame);
        let val = value.unwrap_or(0.0);
        assert!(val < -10.0 && val > -490.0);
        const { assert!(MAX_DELTA <= 0.1 + f64::EPSILON) };
    }

    #[test]
    fn reduced_and_off_motion_snap_immediately_without_frames() {
        for pref in [MotionPreference::Reduced, MotionPreference::Off] {
            let mut ctrl = FollowEdgeController::new();
            let needs_frame = ctrl.update_target_with_preference(
                0.0,
                -320.0,
                FollowDisposition::Follow,
                2.0,
                pref,
            );
            assert!(!needs_frame);
            assert!(!ctrl.is_active());
            assert_eq!(ctrl.track_count(), 0);
            assert_eq!(ctrl.current_value(), Some(-320.0));
            assert_eq!(ctrl.target_value(), Some(-320.0));
            assert_eq!(ctrl.tick(2.0), (Some(-320.0), false));
            assert_eq!(ctrl.tick(2.016), (None, false));
        }
    }

    #[test]
    fn active_action_honors_global_reduced_preference() {
        let (_restore, _guard) = PrefGuard::set(MotionPreference::Reduced);
        let mut ctrl = FollowEdgeController::new();
        let needs_frame = ctrl.update_target(0.0, -180.0, FollowDisposition::Follow, 0.0);
        assert!(!needs_frame);
        assert_eq!(ctrl.track_count(), 0);
        assert_eq!(ctrl.tick(0.0), (Some(-180.0), false));
    }

    #[test]
    fn hold_disposition_cancels_following() {
        let mut ctrl = FollowEdgeController::new();
        ctrl.update_target_with_preference(
            0.0,
            -200.0,
            FollowDisposition::Follow,
            0.0,
            MotionPreference::Full,
        );
        assert!(ctrl.is_active());

        // Auto-scroll turned off or user scrolled away.
        assert!(!ctrl.update_target_with_preference(
            -50.0,
            -250.0,
            FollowDisposition::Hold,
            0.016,
            MotionPreference::Full
        ));
        assert!(!ctrl.is_active());
        assert_eq!(ctrl.track_count(), 0);
        assert_eq!(ctrl.target_value(), None);

        // Re-engage and disengage again cleanly.
        ctrl.update_target_with_preference(
            -50.0,
            -250.0,
            FollowDisposition::Follow,
            0.032,
            MotionPreference::Full,
        );
        assert!(ctrl.is_active());
        assert!(!ctrl.update_target_with_preference(
            -10.0,
            -300.0,
            FollowDisposition::Hold,
            0.048,
            MotionPreference::Full
        ));
        assert!(!ctrl.is_active());
        assert_eq!(ctrl.track_count(), 0);
        assert_eq!(ctrl.target_value(), None);
    }

    #[test]
    fn user_scrolled_away_distinguishes_growth_from_scroll_up() {
        let mut ctrl = FollowEdgeController::new();
        assert!(!ctrl.user_scrolled_away(-100.0, 100.0));
        assert!(!ctrl.user_scrolled_away(-80.0, 100.0));
        assert!(ctrl.user_scrolled_away(-70.0, 100.0));

        // While animating at -100 toward -200, growing max_offset to 300 must
        // not falsely read as the user scrolling away.
        ctrl.update_target_with_preference(
            -100.0,
            -200.0,
            FollowDisposition::Follow,
            0.0,
            MotionPreference::Full,
        );
        assert!(!ctrl.user_scrolled_away(-100.0, 300.0));
        // Scrolling noticeably upward past the animated offset does disengage.
        assert!(ctrl.user_scrolled_away(-50.0, 300.0));
    }

    #[test]
    fn cancel_drops_track_and_clears_state_and_bytes_stay_bounded() {
        let mut ctrl = FollowEdgeController::new();
        assert_eq!(ctrl.estimated_bytes(), 0);

        ctrl.update_target_with_preference(
            0.0,
            -400.0,
            FollowDisposition::Follow,
            0.0,
            MotionPreference::Full,
        );
        assert_eq!(ctrl.track_count(), 1);
        assert!(ctrl.estimated_bytes() > 0);
        assert!(ctrl.estimated_bytes() < 512);

        ctrl.cancel();
        assert!(!ctrl.is_active());
        assert_eq!(ctrl.track_count(), 0);
        assert_eq!(ctrl.current_value(), None);
        assert_eq!(ctrl.target_value(), None);
        assert_eq!(ctrl.tick(0.016), (None, false));
    }

    #[test]
    fn idle_after_non_finite_or_tiny_delta_does_not_allocate_track() {
        let mut ctrl = FollowEdgeController::new();
        assert!(!ctrl.update_target_with_preference(
            f32::NAN,
            -100.0,
            FollowDisposition::Follow,
            0.0,
            MotionPreference::Full
        ));
        assert!(!ctrl.update_target_with_preference(
            -100.0,
            -100.0005,
            FollowDisposition::Follow,
            0.0,
            MotionPreference::Full
        ));
        assert_eq!(ctrl.track_count(), 0);
        assert!(!ctrl.is_active());
    }

    #[test]
    fn idle_clock_reseed_avoids_spurious_max_delta_jump_after_pause() {
        let mut ctrl = FollowEdgeController::new();
        ctrl.update_target_with_preference(
            0.0,
            -100.0,
            FollowDisposition::Follow,
            0.0,
            MotionPreference::Full,
        );
        let mut now = 0.0;
        for _ in 0..600 {
            now += 1.0 / 60.0;
            if !ctrl.tick(now).1 {
                break;
            }
        }
        ctrl.sweep();
        assert_eq!(ctrl.track_count(), 0);

        // Long idle pause of 10 seconds before a new message arrives.
        let resume_time = now + 10.0;
        ctrl.update_target_with_preference(
            -100.0,
            -300.0,
            FollowDisposition::Follow,
            resume_time,
            MotionPreference::Full,
        );
        let (first_val, needs_frame) = ctrl.tick(resume_time + 1.0 / 60.0);
        assert!(needs_frame);
        let delta_moved = (first_val.unwrap_or(-100.0) - (-100.0)).abs();
        assert!(
            delta_moved < 10.0,
            "first frame after idle moved {delta_moved}px, expected small 16ms step"
        );
    }
}
