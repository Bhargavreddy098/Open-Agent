//! Cross-cutting Phase 4, Slice 1 regression tests for chat layout, composer
//! geometry, reading-spine clamping, follow-edge scrolling, and reduced motion.
//!
//! All tests are pure headless unit tests (no `Window`/`TestAppContext`, because
//! `gpui-kit/test-support` is not enabled in the workspace manifest) and never
//! mutate the process-global motion preference.

use super::follow_edge::{
    FOLLOW_EDGE_ELEMENT_ID, FOLLOW_EDGE_ID, FollowDisposition, FollowEdgeController,
    STICKY_BOTTOM_THRESHOLD_PX,
};
use super::resolve_column_width;
use openagent_protocol::MotionPreference;
use openagent_theme::motion::{MotionKind, MotionProperty, OwnerId, Preset, ReducedAction, policy};
use openagent_theme::tokens::{
    COMPOSER_GUTTER, COMPOSER_MAX_HEIGHT, COMPOSER_MIN_HEIGHT, COMPOSER_PAD_BOTTOM,
    COMPOSER_PAD_TOP, COMPOSER_RADIUS, SESSION_DEFAULT, SESSION_FOCUSED, SESSION_WIDE,
    SessionWidth,
};

const SIDEBAR_WIDTH_PX: f32 = 268.0;
const INSPECTOR_WIDTH_PX: f32 = 340.0;
const USER_BUBBLE_MAX_WIDTH_PX: f32 = 620.0;
const EXPECTED_GUTTER_PX: f32 = 12.0;

fn approx_eq(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn session_width_cycles_default_focused_wide_default_with_labels() {
    let start = SessionWidth::Default;
    assert_eq!(start.label(), "Default");
    assert!(approx_eq(start.width(), SESSION_DEFAULT));

    let focused = start.next();
    assert_eq!(focused, SessionWidth::Focused);
    assert_eq!(focused.label(), "Focused");
    assert!(approx_eq(focused.width(), SESSION_FOCUSED));

    let wide = focused.next();
    assert_eq!(wide, SessionWidth::Wide);
    assert_eq!(wide.label(), "Wide");
    assert!(approx_eq(wide.width(), SESSION_WIDE));

    assert_eq!(wide.next(), SessionWidth::Default);
    const {
        assert!(SESSION_FOCUSED < SESSION_DEFAULT && SESSION_DEFAULT < SESSION_WIDE);
    }
}

#[test]
fn pane_bounds_diverge_from_viewport_when_sidebar_or_inspector_are_open() {
    let viewport_width = 1280.0_f32;
    let total_gutter = EXPECTED_GUTTER_PX * 2.0;

    // Wide mode with full viewport fits 1000 px.
    let full_window_col = resolve_column_width(SessionWidth::Wide, viewport_width);
    assert!(approx_eq(full_window_col, SESSION_WIDE));

    // With sidebar open (268 px), actual chat pane is 1012 px -> 988 px after gutters.
    let with_sidebar_pane = viewport_width - SIDEBAR_WIDTH_PX;
    let with_sidebar_col = resolve_column_width(SessionWidth::Wide, with_sidebar_pane);
    assert!(approx_eq(
        with_sidebar_col,
        with_sidebar_pane - total_gutter
    ));
    assert!(with_sidebar_col < full_window_col);

    // With both sidebar and inspector open, pane is 672 px -> 648 px column for both Default and Wide.
    let split_pane = viewport_width - SIDEBAR_WIDTH_PX - INSPECTOR_WIDTH_PX;
    let expected_split_col = split_pane - total_gutter;
    assert!(approx_eq(
        resolve_column_width(SessionWidth::Default, split_pane),
        expected_split_col
    ));
    assert!(approx_eq(
        resolve_column_width(SessionWidth::Wide, split_pane),
        expected_split_col
    ));
    // Focused (488 px) still fits comfortably inside the 672 px split pane.
    assert!(approx_eq(
        resolve_column_width(SessionWidth::Focused, split_pane),
        SESSION_FOCUSED
    ));
}

#[test]
fn resolve_column_width_clamps_narrow_and_falls_back_on_invalid_panes() {
    let total_gutter = COMPOSER_GUTTER.as_f32() * 2.0;
    assert!(approx_eq(COMPOSER_GUTTER.as_f32(), EXPECTED_GUTTER_PX));
    assert!(approx_eq(total_gutter, 24.0));

    // Pane narrower than gutters clamps column to 0 rather than going negative.
    for mode in [
        SessionWidth::Focused,
        SessionWidth::Default,
        SessionWidth::Wide,
    ] {
        assert!(approx_eq(resolve_column_width(mode, 16.0), 0.0));
        assert!(approx_eq(resolve_column_width(mode, 24.0), 0.0));
        // Exact formula match across a representative narrow pane.
        let narrow = 380.0_f32;
        let expected = mode.width().min((narrow - total_gutter).max(0.0));
        assert!(approx_eq(resolve_column_width(mode, narrow), expected));
        // Non-positive and non-finite pane measurements fall back to the mode's requested width.
        for invalid in [0.0_f32, -120.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(approx_eq(resolve_column_width(mode, invalid), mode.width()));
        }
    }
}

#[test]
fn user_bubble_width_never_exceeds_focused_column_or_narrow_pane() {
    let wide_pane = 1440.0_f32;
    assert!(approx_eq(
        resolve_column_width(SessionWidth::Focused, wide_pane).min(USER_BUBBLE_MAX_WIDTH_PX),
        SESSION_FOCUSED
    ));
    assert!(approx_eq(
        resolve_column_width(SessionWidth::Default, wide_pane).min(USER_BUBBLE_MAX_WIDTH_PX),
        USER_BUBBLE_MAX_WIDTH_PX
    ));
    assert!(approx_eq(
        resolve_column_width(SessionWidth::Wide, wide_pane).min(USER_BUBBLE_MAX_WIDTH_PX),
        USER_BUBBLE_MAX_WIDTH_PX
    ));

    let narrow_pane = 420.0_f32;
    let narrow_col = resolve_column_width(SessionWidth::Wide, narrow_pane);
    let bubble_max = narrow_col.min(USER_BUBBLE_MAX_WIDTH_PX);
    assert!(bubble_max <= narrow_col);
    assert!(approx_eq(
        bubble_max,
        narrow_pane - EXPECTED_GUTTER_PX * 2.0
    ));
}

#[test]
fn composer_height_tokens_reserve_bounded_internal_scroll_budget() {
    assert!(COMPOSER_RADIUS.as_f32() > 0.0);
    assert!(COMPOSER_MIN_HEIGHT.as_f32() > 0.0);
    assert!(COMPOSER_MIN_HEIGHT < COMPOSER_MAX_HEIGHT);

    let prompt_max_h = COMPOSER_MAX_HEIGHT - COMPOSER_PAD_TOP - COMPOSER_PAD_BOTTOM;
    assert!(prompt_max_h.as_f32() > 0.0);
    assert!(prompt_max_h < COMPOSER_MAX_HEIGHT);
    // At ~20 px line height, the capped editor budget fits multiple lines before scrolling.
    assert!(prompt_max_h.as_f32() >= 160.0);
    assert!(COMPOSER_MAX_HEIGHT.as_f32() <= 260.0);
    // Exact arithmetic matches the shared padding tokens used by both Composer and ChatWorkspaceView.
    assert!(approx_eq(
        prompt_max_h.as_f32() + COMPOSER_PAD_TOP.as_f32() + COMPOSER_PAD_BOTTOM.as_f32(),
        COMPOSER_MAX_HEIGHT.as_f32()
    ));
}

#[test]
fn follow_edge_streams_retargets_disengages_and_cleans_up_to_zero_tracks() {
    let mut ctrl = FollowEdgeController::new();
    assert_eq!(ctrl.id(), FOLLOW_EDGE_ID);
    assert_eq!(ctrl.id().owner, OwnerId::CHAT);
    assert_eq!(ctrl.id().element, FOLLOW_EDGE_ELEMENT_ID);
    assert_eq!(ctrl.id().property, MotionProperty::OffsetY);
    assert_eq!(ctrl.preset(), Preset::Settle);
    assert_eq!(ctrl.track_count(), 0);
    assert_eq!(ctrl.estimated_bytes(), 0);

    // Non-finite max offset safely clamps to 0.0; near-bottom respects sticky threshold.
    assert!(approx_eq(
        FollowEdgeController::target_for_max_offset(f32::NAN),
        0.0
    ));
    assert!(approx_eq(
        FollowEdgeController::target_for_max_offset(-50.0),
        0.0
    ));
    assert!(approx_eq(
        FollowEdgeController::target_for_max_offset(320.0),
        -320.0
    ));
    assert!(FollowEdgeController::is_near_bottom(
        -320.0 + STICKY_BOTTOM_THRESHOLD_PX,
        320.0,
        STICKY_BOTTOM_THRESHOLD_PX
    ));
    assert!(!FollowEdgeController::is_near_bottom(
        -320.0 + STICKY_BOTTOM_THRESHOLD_PX + 1.0,
        320.0,
        STICKY_BOTTOM_THRESHOLD_PX
    ));

    // Stream chunk 1 -> chunk 2 -> chunk 3 retarget smoothly without multiplying tracks.
    let mut now = 0.0;
    let mut last_y = 0.0_f32;
    for target in [-140.0_f32, -280.0, -460.0] {
        let scheduled = ctrl.update_target_with_preference(
            last_y,
            target,
            FollowDisposition::Follow,
            now,
            MotionPreference::Full,
        );
        assert!(scheduled);
        assert_eq!(ctrl.track_count(), 1);
        assert!(ctrl.estimated_bytes() > 0 && ctrl.estimated_bytes() < 512);
        for _ in 0..4 {
            now += 1.0 / 60.0;
            if let (Some(v), _) = ctrl.tick(now) {
                last_y = v;
            }
        }
    }

    // Content growing further does not count as user scroll-away during active tracking.
    assert!(!ctrl.user_scrolled_away(last_y, 700.0));
    // Scrolling upward well past the animated offset disengages follow-edge.
    assert!(ctrl.user_scrolled_away(last_y + STICKY_BOTTOM_THRESHOLD_PX + 20.0, 700.0));

    // Hold cancels cleanly and leaves zero tracks behind.
    assert!(!ctrl.update_target_with_preference(
        last_y + 60.0,
        -700.0,
        FollowDisposition::Hold,
        now,
        MotionPreference::Full,
    ));
    assert!(!ctrl.is_active());
    assert_eq!(ctrl.track_count(), 0);
    assert_eq!(ctrl.target_value(), None);

    // Resume following to bottom, settle completely, and sweep back to zero live tracks.
    assert!(ctrl.update_target_with_preference(
        last_y,
        -700.0,
        FollowDisposition::Follow,
        now + 0.016,
        MotionPreference::Full,
    ));
    let mut settle_t = now + 0.016;
    let mut settled = false;
    for _ in 0..600 {
        settle_t += 1.0 / 60.0;
        if !ctrl.tick(settle_t).1 {
            settled = true;
            break;
        }
    }
    assert!(settled);
    ctrl.sweep();
    assert!(!ctrl.is_active());
    assert_eq!(ctrl.track_count(), 0);
    assert!(ctrl.current_value().is_some_and(|v| approx_eq(v, -700.0)));
}

#[test]
fn reduced_and_off_motion_policies_skip_follow_edge_frames_and_layout_interpolation() {
    for pref in [MotionPreference::Reduced, MotionPreference::Off] {
        let mut ctrl = FollowEdgeController::new();
        let needs_frame =
            ctrl.update_target_with_preference(0.0, -420.0, FollowDisposition::Follow, 1.0, pref);
        assert!(!needs_frame);
        assert!(!ctrl.is_active());
        assert_eq!(ctrl.track_count(), 0);
        assert_eq!(ctrl.estimated_bytes(), 0);
        assert_eq!(ctrl.tick(1.0), (Some(-420.0), false));
        assert_eq!(ctrl.tick(1.016), (None, false));
        assert_eq!(policy(MotionKind::Layout, pref), ReducedAction::Immediate);
        assert_eq!(policy(MotionKind::Loop, pref), ReducedAction::Immediate);
    }

    assert_eq!(
        policy(MotionKind::Layout, MotionPreference::Full),
        ReducedAction::Full
    );
    assert_eq!(
        policy(MotionKind::Appearance, MotionPreference::Reduced),
        ReducedAction::OpacityFade
    );
    assert_eq!(
        policy(MotionKind::Appearance, MotionPreference::Off),
        ReducedAction::Immediate
    );
    assert_eq!(
        policy(MotionKind::Loop, MotionPreference::Full),
        ReducedAction::Full
    );
}
