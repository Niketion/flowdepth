//! Persisted motion accessibility preference.
//!
//! This module is pure data and serialization logic with no GUI dependency so
//! the saved-state layer can round-trip user motion choices independently of
//! the desktop shell.

use serde::{Deserialize, Serialize};

/// User-selected motion and animation accessibility preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionPreference {
    /// Default motion: essential and decorative UI motion plus mascot motion.
    #[default]
    Standard,
    /// Essential UI feedback only; decorative motion and mascot motion are off.
    Reduced,
    /// No decorative or mascot animation; live market data updates stay live.
    Disabled,
}

impl MotionPreference {
    /// Every preference in display order.
    pub const ALL: [MotionPreference; 3] = [
        MotionPreference::Standard,
        MotionPreference::Reduced,
        MotionPreference::Disabled,
    ];

    /// Short human-readable option label.
    pub fn label(self) -> &'static str {
        match self {
            MotionPreference::Standard => "Standard",
            MotionPreference::Reduced => "Reduced motion",
            MotionPreference::Disabled => "Disabled",
        }
    }

    /// Accessible description for the option card and settings copy.
    pub fn description(self) -> &'static str {
        match self {
            MotionPreference::Standard => {
                "Default transitions, mascot motion, and subtle interface feedback."
            }
            MotionPreference::Reduced => {
                "Keeps essential interface feedback but removes mascot motion and decorative transitions."
            }
            MotionPreference::Disabled => {
                "Removes decorative animations and motion. Live market data stays unaffected."
            }
        }
    }

    /// Whether short, essential or subtle UI microtransitions may run.
    pub fn allows_microtransitions(self) -> bool {
        !self.is_disabled()
    }

    /// Whether decorative mascot motion may run.
    pub fn allows_mascot_motion(self) -> bool {
        matches!(self, MotionPreference::Standard)
    }

    /// Whether decorative motion is fully disabled.
    pub fn is_disabled(self) -> bool {
        matches!(self, MotionPreference::Disabled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_round_trip_through_serde() {
        for (preference, serialized) in [
            (MotionPreference::Standard, "\"standard\""),
            (MotionPreference::Reduced, "\"reduced\""),
            (MotionPreference::Disabled, "\"disabled\""),
        ] {
            let json = serde_json::to_string(&preference).expect("serialize preference");
            assert_eq!(json, serialized);
            let restored: MotionPreference =
                serde_json::from_str(&json).expect("deserialize preference");
            assert_eq!(restored, preference);
        }
    }

    #[test]
    fn preference_catalog_and_predicates_are_consistent() {
        assert_eq!(MotionPreference::ALL.len(), 3);
        assert_eq!(MotionPreference::default(), MotionPreference::Standard);
        for preference in MotionPreference::ALL {
            assert!(!preference.label().trim().is_empty());
            assert!(!preference.description().trim().is_empty());
        }
        assert!(MotionPreference::Standard.allows_microtransitions());
        assert!(MotionPreference::Standard.allows_mascot_motion());
        assert!(MotionPreference::Reduced.allows_microtransitions());
        assert!(!MotionPreference::Reduced.allows_mascot_motion());
        assert!(!MotionPreference::Disabled.allows_microtransitions());
        assert!(!MotionPreference::Disabled.allows_mascot_motion());
        assert!(MotionPreference::Disabled.is_disabled());
        assert!(
            MotionPreference::Disabled
                .description()
                .to_ascii_lowercase()
                .contains("live market data stays unaffected")
        );
    }

    #[test]
    fn legacy_state_without_motion_preference_deserializes_as_none() {
        let legacy = serde_json::json!({
            "saved_state_version": crate::config::state::CURRENT_SAVED_STATE_VERSION,
            "layout_manager": { "layouts": [], "active_layout": null }
        });
        let state: crate::State = serde_json::from_value(legacy).expect("legacy state");
        assert_eq!(state.motion_preference, None);
        assert_eq!(
            state.saved_state_version,
            crate::config::state::CURRENT_SAVED_STATE_VERSION
        );

        let explicit = state.with_motion_preference(Some(MotionPreference::Reduced));
        let json = serde_json::to_value(&explicit).expect("serialize state");
        assert_eq!(json["motion_preference"], "reduced");
        let restored: crate::State = serde_json::from_value(json).expect("restore state");
        assert_eq!(restored.motion_preference, Some(MotionPreference::Reduced));
    }

    #[test]
    fn none_motion_preference_is_omitted_when_serialized() {
        let state = crate::State::default();
        let json = serde_json::to_value(&state).expect("serialize state");
        assert!(json.get("motion_preference").is_none());
    }
}
