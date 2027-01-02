//! Focused motion system: persistence-aware accessibility preference,
//! lifecycle-aware animation context, and lightweight UI transitions.
//!
//! Decorative animation must never delay interaction, shift layout, invalidate
//! chart canvases, or keep running when the window or surface is not visible.

use std::time::{Duration, Instant};

use data::MotionPreference;

use crate::widget::mascot::NeriState;

/// Toggle microtransition duration.
pub const DURATION_TOGGLE_MS: u64 = 140;
/// Dropdown and command palette entry duration.
pub const DURATION_DROPDOWN_MS: u64 = 150;
/// Settings category and panel transition duration.
pub const DURATION_CATEGORY_MS: u64 = 100;
/// Modal and toast entry transition duration.
pub const DURATION_MODAL_TOAST_MS: u64 = 190;
/// Startup brand mark reveal duration.
pub const DURATION_STARTUP_MS: u64 = 750;
/// One full Neri ambient motion cycle in seconds.
pub const NERI_CYCLE_SECS: f32 = 2.5;

/// One-shot mascot states finish after this many seconds.
pub const NERI_ONE_SHOT_SECS: f32 = 0.9;

/// Essential transitions under reduced motion use a short bounded duration.
const REDUCED_ESSENTIAL_MAX_MS: u64 = 80;

/// Returns whether the operating system currently requests reduced motion.
///
/// On Windows this reads `SPI_GETCLIENTAREAANIMATION` from the already-linked
/// Windows API. Other desktop platforms currently return `false` because this
/// build does not query their motion accessibility APIs yet.
pub fn os_prefers_reduced_motion() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
        };

        let mut animations_enabled: i32 = 1;
        let result = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut animations_enabled as *mut i32).cast(),
                0,
            )
        };
        result != 0 && animations_enabled == 0
    }

    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Resolves the effective motion preference from an explicit saved choice and
/// the current OS reduced-motion state.
pub fn effective_preference(
    saved: Option<MotionPreference>,
    os_reduced_motion: bool,
) -> MotionPreference {
    match saved {
        Some(preference) => preference,
        None if os_reduced_motion => MotionPreference::Reduced,
        None => MotionPreference::Standard,
    }
}

/// Explicit lifecycle snapshot for decorative motion decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MotionContext {
    pub preference: MotionPreference,
    pub window_visible: bool,
    pub now: Instant,
}

impl MotionContext {
    pub fn new(preference: MotionPreference, window_visible: bool, now: Instant) -> Self {
        Self {
            preference,
            window_visible,
            now,
        }
    }

    /// Whether the mascot may animate on a surface in the given state.
    pub fn should_animate_mascot(
        &self,
        state: NeriState,
        surface_visible: bool,
        state_active: bool,
    ) -> bool {
        self.preference.allows_mascot_motion()
            && self.window_visible
            && surface_visible
            && state_active
            && matches!(
                state,
                NeriState::Welcome
                    | NeriState::Connecting
                    | NeriState::Updating
                    | NeriState::Celebrate
            )
    }

    /// Whether decorative UI motion may run on a visible surface.
    pub fn should_animate_ui(&self, surface_visible: bool) -> bool {
        !self.preference.is_disabled() && self.window_visible && surface_visible
    }

    /// Computes the mascot phase in `0.0..1.0`.
    ///
    /// Looping states wrap after [`NERI_CYCLE_SECS`]. One-shot states return
    /// `None` after [`NERI_ONE_SHOT_SECS`] so the widget automatically stops
    /// requesting animation work.
    pub fn mascot_phase(
        &self,
        state: NeriState,
        surface_visible: bool,
        state_active: bool,
        started_at: Instant,
    ) -> Option<f32> {
        if !self.should_animate_mascot(state, surface_visible, state_active) {
            return None;
        }
        let elapsed = self.now.saturating_duration_since(started_at).as_secs_f32();
        match state {
            NeriState::Welcome | NeriState::Connecting => Some((elapsed / NERI_CYCLE_SECS).fract()),
            NeriState::Updating | NeriState::Celebrate => {
                if elapsed < NERI_ONE_SHOT_SECS {
                    Some((elapsed / NERI_ONE_SHOT_SECS).clamp(0.0, 1.0))
                } else {
                    None
                }
            }
            NeriState::Searching
            | NeriState::Sleeping
            | NeriState::Offline
            | NeriState::Repairing => None,
        }
    }
}

/// Small wrapper around [`iced_core::Animation`] with accessibility gating and
/// an immediate-snap path for disabled or non-essential reduced-motion motion.
#[derive(Debug, Clone)]
pub struct UiTransition {
    animation: iced_core::Animation<bool>,
    target: bool,
    pub duration: Duration,
    pub essential: bool,
}

impl UiTransition {
    /// Creates a transition starting at `initial` in that state.
    pub fn new(initial: bool, duration: Duration, essential: bool) -> Self {
        Self {
            animation: build_animation(initial, duration),
            target: initial,
            duration,
            essential,
        }
    }

    fn animates(&self, ctx: &MotionContext) -> bool {
        if !ctx.window_visible || ctx.preference.is_disabled() {
            return false;
        }
        if self.essential {
            ctx.preference.allows_microtransitions()
        } else {
            matches!(ctx.preference, MotionPreference::Standard)
        }
    }

    /// Sets the transition target. Disallowed motion snaps immediately.
    pub fn set_target(&mut self, target: bool, ctx: &MotionContext) {
        if target == self.target {
            return;
        }
        self.target = target;

        if !self.animates(ctx) {
            self.animation = build_animation(target, self.duration);
            return;
        }

        let duration = if ctx.preference == MotionPreference::Reduced {
            self.duration
                .min(Duration::from_millis(REDUCED_ESSENTIAL_MAX_MS))
        } else {
            self.duration
        };
        self.animation = self.animation.clone().duration(duration);
        self.animation.go_mut(target, ctx.now);
    }

    /// Current progress in `0.0..=1.0` (or the snapped target value).
    pub fn progress(&self, ctx: &MotionContext) -> f32 {
        if !self.animates(ctx) {
            return if self.target { 1.0 } else { 0.0 };
        }
        self.animation
            .interpolate(0.0_f32, 1.0_f32, ctx.now)
            .clamp(0.0, 1.0)
    }

    /// Whether the transition is currently in progress.
    pub fn is_animating(&self, ctx: &MotionContext) -> bool {
        self.animates(ctx) && self.animation.is_animating(ctx.now)
    }
}

fn build_animation(state: bool, duration: Duration) -> iced_core::Animation<bool> {
    iced_core::Animation::new(state)
        .duration(duration)
        .easing(iced_core::animation::Easing::EaseOutCubic)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(preference: MotionPreference, now: Instant) -> MotionContext {
        MotionContext {
            preference,
            window_visible: true,
            now,
        }
    }

    #[test]
    fn effective_preference_honors_explicit_choice_and_os_default() {
        assert_eq!(
            effective_preference(None, false),
            MotionPreference::Standard
        );
        assert_eq!(effective_preference(None, true), MotionPreference::Reduced);
        for preference in MotionPreference::ALL {
            assert_eq!(effective_preference(Some(preference), false), preference);
            assert_eq!(effective_preference(Some(preference), true), preference);
        }
    }

    #[test]
    fn should_animate_mascot_covers_all_states_and_lifecycle_gates() {
        let now = Instant::now();
        let standard = ctx(MotionPreference::Standard, now);
        assert!(standard.should_animate_ui(true));

        for state in NeriState::ALL {
            let expected = matches!(
                state,
                NeriState::Welcome
                    | NeriState::Connecting
                    | NeriState::Updating
                    | NeriState::Celebrate
            );
            assert_eq!(standard.should_animate_mascot(state, true, true), expected);
            assert!(!standard.should_animate_mascot(state, false, true));
            assert!(!standard.should_animate_mascot(state, true, false));
        }

        let hidden = MotionContext {
            window_visible: false,
            ..standard
        };
        assert!(!hidden.should_animate_mascot(NeriState::Welcome, true, true));
        assert!(!hidden.should_animate_ui(true));

        for state in NeriState::ALL {
            for preference in [MotionPreference::Reduced, MotionPreference::Disabled] {
                let context = ctx(preference, now);
                assert!(!context.should_animate_mascot(state, true, true));
            }
            let disabled = ctx(MotionPreference::Disabled, now);
            assert!(!disabled.should_animate_ui(true));
            assert!(!disabled.should_animate_ui(false));
            let reduced = ctx(MotionPreference::Reduced, now);
            assert!(reduced.should_animate_ui(true));
            assert!(!reduced.should_animate_ui(false));
        }
    }

    #[test]
    fn mascot_phase_loops_and_terminates_one_shot_states() {
        let started = Instant::now();
        let standard = MotionContext::new(MotionPreference::Standard, true, started);
        assert_eq!(
            standard.mascot_phase(NeriState::Welcome, true, true, started),
            Some(0.0)
        );
        let quarter = started + Duration::from_secs_f32(NERI_CYCLE_SECS / 4.0);
        let quarter_ctx = MotionContext::new(MotionPreference::Standard, true, quarter);
        let phase = quarter_ctx
            .mascot_phase(NeriState::Welcome, true, true, started)
            .expect("welcome phase");
        assert!((phase - 0.25).abs() < 0.02);
        let wrap = started + Duration::from_secs_f32(NERI_CYCLE_SECS * 1.25);
        let wrap_ctx = MotionContext::new(MotionPreference::Standard, true, wrap);
        let wrapped = wrap_ctx
            .mascot_phase(NeriState::Connecting, true, true, started)
            .expect("connecting phase");
        assert!((wrapped - 0.25).abs() < 0.02);

        let updating = standard
            .mascot_phase(NeriState::Updating, true, true, started)
            .expect("one-shot starts");
        assert_eq!(updating, 0.0);
        let middle = MotionContext::new(
            MotionPreference::Standard,
            true,
            started + Duration::from_millis(450),
        )
        .mascot_phase(NeriState::Celebrate, true, true, started)
        .expect("one-shot middle");
        assert!((0.0..1.0).contains(&middle) && middle > 0.0);
        let finished = MotionContext::new(
            MotionPreference::Standard,
            true,
            started + Duration::from_millis(900),
        );
        assert_eq!(
            finished.mascot_phase(NeriState::Updating, true, true, started),
            None
        );
        assert_eq!(
            finished.mascot_phase(NeriState::Celebrate, true, true, started),
            None
        );

        for static_state in [
            NeriState::Searching,
            NeriState::Sleeping,
            NeriState::Offline,
            NeriState::Repairing,
        ] {
            assert_eq!(
                standard.mascot_phase(static_state, true, true, started),
                None
            );
        }
        assert_eq!(
            standard.mascot_phase(NeriState::Welcome, false, true, started),
            None
        );
        assert_eq!(
            standard.mascot_phase(NeriState::Welcome, true, false, started),
            None
        );
        for preference in [MotionPreference::Reduced, MotionPreference::Disabled] {
            let context = ctx(preference, started);
            assert_eq!(
                context.mascot_phase(NeriState::Welcome, true, true, started),
                None
            );
        }
    }

    #[test]
    fn ui_transition_snaps_when_disabled_and_for_reduced_optional_motion() {
        let t0 = Instant::now();
        let disabled = ctx(MotionPreference::Disabled, t0);
        let mut transition =
            UiTransition::new(false, Duration::from_millis(DURATION_DROPDOWN_MS), false);
        transition.set_target(true, &disabled);
        assert_eq!(transition.progress(&disabled), 1.0);
        assert!(!transition.is_animating(&disabled));

        transition.set_target(false, &disabled);
        assert_eq!(transition.progress(&disabled), 0.0);
        assert!(!transition.is_animating(&disabled));

        let reduced = ctx(MotionPreference::Reduced, t0);
        let mut optional =
            UiTransition::new(false, Duration::from_millis(DURATION_DROPDOWN_MS), false);
        optional.set_target(true, &reduced);
        assert_eq!(optional.progress(&reduced), 1.0);
        assert!(!optional.is_animating(&reduced));
    }

    #[test]
    fn ui_transition_reduced_essential_is_bounded() {
        let t0 = Instant::now();
        let reduced = ctx(MotionPreference::Reduced, t0);
        let mut essential =
            UiTransition::new(false, Duration::from_millis(DURATION_TOGGLE_MS), true);
        essential.set_target(true, &reduced);
        let start = essential.progress(&reduced);
        assert!(start < 1.0);
        assert!(essential.is_animating(&reduced));
        let mid = ctx(MotionPreference::Reduced, t0 + Duration::from_millis(40));
        let mid_progress = essential.progress(&mid);
        assert!(mid_progress > start && mid_progress < 1.0);
        let done = ctx(
            MotionPreference::Reduced,
            t0 + Duration::from_millis(REDUCED_ESSENTIAL_MAX_MS + 1),
        );
        assert_eq!(essential.progress(&done), 1.0);
        assert!(!essential.is_animating(&done));
    }

    #[test]
    fn ui_transition_completes_automatically_under_standard() {
        let t0 = Instant::now();
        let standard = ctx(MotionPreference::Standard, t0);
        let mut transition =
            UiTransition::new(false, Duration::from_millis(DURATION_MODAL_TOAST_MS), false);
        assert_eq!(transition.progress(&standard), 0.0);
        assert!(!transition.is_animating(&standard));
        transition.set_target(true, &standard);
        assert_eq!(transition.progress(&standard), 0.0);
        assert!(transition.is_animating(&standard));
        let mid = ctx(MotionPreference::Standard, t0 + Duration::from_millis(90));
        let mid_progress = transition.progress(&mid);
        assert!(mid_progress > 0.0 && mid_progress < 1.0);
        let done = ctx(
            MotionPreference::Standard,
            t0 + Duration::from_millis(DURATION_MODAL_TOAST_MS + 20),
        );
        assert_eq!(transition.progress(&done), 1.0);
        assert!(!transition.is_animating(&done));

        transition.set_target(false, &done);
        assert_eq!(transition.progress(&done), 1.0);
        let finished = ctx(
            MotionPreference::Standard,
            done.now + Duration::from_millis(DURATION_MODAL_TOAST_MS + 20),
        );
        assert_eq!(transition.progress(&finished), 0.0);
        assert!(!transition.is_animating(&finished));
    }

    #[test]
    fn ui_transition_terminates_with_newer_redraw_timestamp() {
        let t0 = Instant::now();
        let stored = ctx(MotionPreference::Standard, t0);
        let mut transition =
            UiTransition::new(false, Duration::from_millis(DURATION_MODAL_TOAST_MS), false);
        transition.set_target(true, &stored);
        assert!(transition.is_animating(&stored));

        let redraw_now = t0 + Duration::from_millis(DURATION_MODAL_TOAST_MS + 16);
        let redraw = MotionContext {
            now: redraw_now.max(stored.now),
            ..stored
        };
        assert!(!transition.is_animating(&redraw));
        assert_eq!(transition.progress(&redraw), 1.0);
        assert!(
            transition.is_animating(&stored),
            "the stale stored timestamp would still report animating"
        );
    }

    #[test]
    fn hidden_window_snaps_transitions() {
        let t0 = Instant::now();
        let hidden = MotionContext {
            preference: MotionPreference::Standard,
            window_visible: false,
            now: t0,
        };
        let mut transition =
            UiTransition::new(false, Duration::from_millis(DURATION_TOGGLE_MS), true);
        transition.set_target(true, &hidden);
        assert_eq!(transition.progress(&hidden), 1.0);
        assert!(!transition.is_animating(&hidden));
    }
}
