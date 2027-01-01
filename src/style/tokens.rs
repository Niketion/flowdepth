use data::config::theme::{
    OBSIDIAN_ACCENT, OBSIDIAN_APP_BG, OBSIDIAN_ELEVATED_SURFACE, OBSIDIAN_HIGHLIGHT,
    OBSIDIAN_NEGATIVE, OBSIDIAN_PANEL_SURFACE, OBSIDIAN_POSITIVE, OBSIDIAN_TEXT_PRIMARY,
    contrast_ratio, darken, hex_to_color, lighten, mix_color,
};
use iced::{Color, Theme};
use std::sync::OnceLock;

pub mod spacing {
    pub const XXS: f32 = 2.0;
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 8.0;
    pub const MD: f32 = 12.0;
    pub const LG: f32 = 16.0;
}

pub mod radius {
    pub const XS: f32 = 2.0;
    pub const SM: f32 = 3.0;
    pub const MD: f32 = 4.0;
    pub const LG: f32 = 6.0;
}

pub mod sizing {
    pub const HEADER_HEIGHT: f32 = 44.0;
    pub const STATUS_BAR_HEIGHT: f32 = 30.0;
    pub const NAV_RAIL_WIDTH: f32 = 44.0;
    pub const PANE_HEADER_HEIGHT: f32 = 32.0;
    pub const CONTROL_SM: f32 = 24.0;
    pub const CONTROL_MD: f32 = 28.0;
    pub const CONTROL_LG: f32 = 32.0;
    pub const ICON_XS: u16 = 12;
    pub const ICON_SM: u16 = 14;
    pub const ICON_MD: u16 = 16;
    pub const ICON_LG: u16 = 18;
    pub const PANE_GAP: f32 = 8.0;
}

const _: () = {
    assert!(spacing::XXS < spacing::XS);
    assert!(spacing::XS < spacing::SM);
    assert!(spacing::SM < spacing::MD);
    assert!(spacing::MD < spacing::LG);
    assert!(radius::XS < radius::SM);
    assert!(radius::SM < radius::MD);
    assert!(radius::MD < radius::LG);
    assert!(sizing::HEADER_HEIGHT > sizing::PANE_HEADER_HEIGHT);
    assert!(sizing::HEADER_HEIGHT > sizing::STATUS_BAR_HEIGHT);
    assert!(sizing::NAV_RAIL_WIDTH > 0.0);
    assert!(sizing::CONTROL_SM < sizing::CONTROL_MD);
    assert!(sizing::CONTROL_MD < sizing::CONTROL_LG);
    assert!(sizing::ICON_XS < sizing::ICON_SM);
    assert!(sizing::ICON_SM < sizing::ICON_MD);
    assert!(sizing::ICON_MD < sizing::ICON_LG);
    assert!(sizing::PANE_GAP > 0.0);
};

fn obsidian_color(hex: &str) -> Color {
    hex_to_color(hex).expect("FlowDepth Obsidian palette token must be valid hex")
}

fn ensure_contrast(color: Color, background: Color, minimum: f32, toward: Color) -> Color {
    if contrast_ratio(color, background) >= minimum {
        return color;
    }
    for step in 1..=8 {
        let candidate = mix_color(toward, color, step as f32 / 8.0);
        if contrast_ratio(candidate, background) >= minimum {
            return candidate;
        }
    }
    toward
}

fn best_text_on(background: Color) -> Color {
    if contrast_ratio(Color::BLACK, background) >= contrast_ratio(Color::WHITE, background) {
        Color::BLACK
    } else {
        Color::WHITE
    }
}

/// Picks the preferred text color when it stays readable on `background`;
/// otherwise falls back to whichever of black or white has more contrast.
pub fn readable_text_on(background: Color, preferred: Color, min_contrast: f32) -> Color {
    if contrast_ratio(preferred, background) >= min_contrast {
        preferred
    } else {
        best_text_on(background)
    }
}

fn is_obsidian_theme(theme: &Theme) -> bool {
    theme.to_string() == "FlowDepth Obsidian"
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiTokens {
    pub app_bg: Color,
    pub panel_bg: Color,
    pub header_bg: Color,
    pub elevated_bg: Color,
    pub overlay_bg: Color,
    pub input_bg: Color,
    pub border_subtle: Color,
    pub border_default: Color,
    pub border_strong: Color,
    pub border_focus: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub text_disabled: Color,
    pub text_on_accent: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_pressed: Color,
    pub accent_subtle: Color,
    pub selection_bg: Color,
    pub positive: Color,
    pub positive_subtle: Color,
    pub negative: Color,
    pub negative_subtle: Color,
    pub highlight: Color,
    pub highlight_subtle: Color,
    pub warning: Color,
    pub danger: Color,
    pub stale: Color,
    pub neutral: Color,
    pub control_bg: Color,
    pub control_hover_bg: Color,
    pub control_active_bg: Color,
    pub hover_surface: Color,
    pub divider: Color,
    pub focus_ring: Color,
    pub destructive: Color,
    pub destructive_subtle: Color,
    pub disabled_bg: Color,
    pub is_dark: bool,
}

fn obsidian_palette() -> &'static iced::theme::Palette {
    static PALETTE: OnceLock<iced::theme::Palette> = OnceLock::new();
    PALETTE.get_or_init(|| *Theme::Custom(data::config::theme::default_theme().into()).palette())
}

impl UiTokens {
    pub fn from_palette(palette: &iced::theme::Palette) -> Self {
        if palette == obsidian_palette() {
            return Self::obsidian();
        }
        Self::from_palette_values(palette)
    }

    pub fn from_theme(theme: &Theme) -> Self {
        if is_obsidian_theme(theme) {
            return Self::obsidian();
        }
        Self::from_palette(theme.palette())
    }

    fn from_palette_values(palette: &iced::theme::Palette) -> Self {
        let is_dark = palette.is_dark;
        let base_bg = palette.background.base.color;
        let base_text = palette.background.base.text;
        let anchor = if is_dark { Color::WHITE } else { Color::BLACK };

        let app_bg = if is_dark {
            base_bg
        } else {
            darken(base_bg, 0.025)
        };
        let panel_bg = if is_dark {
            lighten(base_bg, 0.025)
        } else {
            base_bg
        };
        let header_bg = mix_color(base_text, panel_bg, if is_dark { 0.03 } else { 0.02 });
        let elevated_bg = mix_color(base_text, panel_bg, if is_dark { 0.065 } else { 0.045 });
        let overlay_bg = mix_color(base_text, panel_bg, if is_dark { 0.10 } else { 0.06 });
        let input_bg = darken(panel_bg, if is_dark { 0.015 } else { 0.02 });

        let border_subtle = mix_color(base_text, panel_bg, if is_dark { 0.12 } else { 0.14 });
        let border_default = mix_color(base_text, panel_bg, if is_dark { 0.20 } else { 0.22 });
        let border_strong = mix_color(base_text, panel_bg, if is_dark { 0.32 } else { 0.34 });

        let accent = ensure_contrast(palette.primary.base.color, panel_bg, 4.5, anchor);
        let accent_hover = lighten(accent, 0.07);
        let accent_pressed = darken(accent, 0.07);
        let accent_subtle = mix_color(accent, panel_bg, 0.18);
        let selection_bg = mix_color(accent, panel_bg, 0.30);

        let positive = ensure_contrast(palette.success.base.color, panel_bg, 4.5, anchor);
        let positive_subtle = mix_color(positive, panel_bg, 0.18);
        let negative = ensure_contrast(palette.danger.base.color, panel_bg, 4.5, anchor);
        let negative_subtle = mix_color(negative, panel_bg, 0.18);
        let highlight = ensure_contrast(palette.warning.base.color, panel_bg, 4.5, anchor);
        let highlight_subtle = mix_color(highlight, panel_bg, 0.18);

        let control_bg = mix_color(base_text, panel_bg, if is_dark { 0.045 } else { 0.040 });
        let control_hover_bg = mix_color(base_text, panel_bg, if is_dark { 0.085 } else { 0.075 });
        let control_active_bg = mix_color(base_text, panel_bg, if is_dark { 0.130 } else { 0.110 });
        let hover_surface = mix_color(base_text, panel_bg, if is_dark { 0.065 } else { 0.055 });
        let divider = border_subtle;
        let focus_ring = accent;
        let destructive = negative;
        let destructive_subtle = mix_color(destructive, panel_bg, 0.18);
        let disabled_bg = mix_color(base_text, panel_bg, if is_dark { 0.020 } else { 0.015 });

        let text_primary = ensure_contrast(base_text, panel_bg, 4.5, anchor);
        let text_secondary = ensure_contrast(
            mix_color(base_text, panel_bg, 0.78),
            panel_bg,
            4.5,
            text_primary,
        );
        let text_muted = ensure_contrast(
            mix_color(base_text, panel_bg, 0.62),
            panel_bg,
            4.5,
            text_primary,
        );
        let text_disabled = ensure_contrast(
            mix_color(base_text, panel_bg, 0.42),
            disabled_bg,
            3.0,
            text_primary,
        );
        let text_on_accent = best_text_on(accent);

        let warning = highlight;
        let danger = negative;
        let stale = ensure_contrast(
            mix_color(highlight, text_muted, 0.40),
            panel_bg,
            4.5,
            text_primary,
        );
        let neutral = ensure_contrast(
            mix_color(text_muted, panel_bg, 0.60),
            panel_bg,
            3.0,
            text_primary,
        );

        Self {
            app_bg,
            panel_bg,
            header_bg,
            elevated_bg,
            overlay_bg,
            input_bg,
            border_subtle,
            border_default,
            border_strong,
            border_focus: accent,
            text_primary,
            text_secondary,
            text_muted,
            text_disabled,
            text_on_accent,
            accent,
            accent_hover,
            accent_pressed,
            accent_subtle,
            selection_bg,
            positive,
            positive_subtle,
            negative,
            negative_subtle,
            highlight,
            highlight_subtle,
            warning,
            danger,
            stale,
            neutral,
            control_bg,
            control_hover_bg,
            control_active_bg,
            hover_surface,
            divider,
            focus_ring,
            destructive,
            destructive_subtle,
            disabled_bg,
            is_dark,
        }
    }

    fn obsidian() -> Self {
        let app_bg = obsidian_color(OBSIDIAN_APP_BG);
        let panel_bg = obsidian_color(OBSIDIAN_PANEL_SURFACE);
        let elevated_bg = obsidian_color(OBSIDIAN_ELEVATED_SURFACE);
        let text_primary = obsidian_color(OBSIDIAN_TEXT_PRIMARY);
        let accent = obsidian_color(OBSIDIAN_ACCENT);
        let positive = obsidian_color(OBSIDIAN_POSITIVE);
        let negative = obsidian_color(OBSIDIAN_NEGATIVE);
        let highlight = obsidian_color(OBSIDIAN_HIGHLIGHT);
        let text_muted = mix_color(text_primary, panel_bg, 0.62);
        let control_bg = obsidian_color("#151F2B");
        let control_hover_bg = obsidian_color("#1A2736");
        let control_active_bg = obsidian_color("#1E2E40");
        let hover_surface = obsidian_color("#1B2935");

        Self {
            app_bg,
            panel_bg,
            header_bg: panel_bg,
            elevated_bg,
            overlay_bg: elevated_bg,
            input_bg: app_bg,
            border_subtle: mix_color(elevated_bg, panel_bg, 0.55),
            border_default: elevated_bg,
            border_strong: lighten(elevated_bg, 0.06),
            border_focus: accent,
            text_primary,
            text_secondary: mix_color(text_primary, panel_bg, 0.78),
            text_muted,
            text_disabled: mix_color(text_primary, panel_bg, 0.40),
            text_on_accent: app_bg,
            accent,
            accent_hover: lighten(accent, 0.08),
            accent_pressed: darken(accent, 0.08),
            accent_subtle: mix_color(accent, panel_bg, 0.18),
            selection_bg: mix_color(accent, panel_bg, 0.30),
            positive,
            positive_subtle: mix_color(positive, panel_bg, 0.18),
            negative,
            negative_subtle: mix_color(negative, panel_bg, 0.18),
            highlight,
            highlight_subtle: mix_color(highlight, panel_bg, 0.18),
            warning: highlight,
            danger: negative,
            stale: mix_color(highlight, text_muted, 0.35),
            neutral: mix_color(text_muted, panel_bg, 0.55),
            control_bg,
            control_hover_bg,
            control_active_bg,
            hover_surface,
            divider: mix_color(elevated_bg, panel_bg, 0.55),
            focus_ring: accent,
            destructive: negative,
            destructive_subtle: mix_color(negative, panel_bg, 0.18),
            disabled_bg: app_bg,
            is_dark: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use data::config::theme::{color_to_hex, default_theme, legacy_flowsurface_theme};

    fn custom_theme() -> Theme {
        let mut seed = Theme::Dark.seed();
        seed.background = Color::from_rgb8(20, 32, 48);
        seed.text = Color::from_rgb8(230, 236, 244);
        seed.primary = Color::from_rgb8(92, 170, 255);
        seed.success = Color::from_rgb8(64, 200, 140);
        seed.danger = Color::from_rgb8(225, 85, 95);
        seed.warning = Color::from_rgb8(230, 190, 80);
        Theme::custom("Custom Test".to_string(), seed)
    }

    fn classic_theme() -> Theme {
        Theme::Custom(legacy_flowsurface_theme().into())
    }

    fn assert_readable(theme: &Theme, label: &str) {
        let tokens = UiTokens::from_theme(theme);
        assert_eq!(
            UiTokens::from_theme(theme),
            tokens,
            "{label}: derivation must be deterministic"
        );

        for (name, color) in [
            ("text_primary", tokens.text_primary),
            ("text_secondary", tokens.text_secondary),
            ("text_muted", tokens.text_muted),
            ("accent", tokens.accent),
            ("positive", tokens.positive),
            ("negative", tokens.negative),
            ("highlight", tokens.highlight),
            ("warning", tokens.warning),
            ("danger", tokens.danger),
            ("destructive", tokens.destructive),
        ] {
            let ratio = contrast_ratio(color, tokens.panel_bg);
            assert!(
                ratio >= 4.5,
                "{label}: {name} contrast {ratio:.2} on panel_bg must be >= 4.5"
            );
        }

        for (name, surface) in [
            ("control_bg", tokens.control_bg),
            ("control_hover_bg", tokens.control_hover_bg),
            ("control_active_bg", tokens.control_active_bg),
            ("hover_surface", tokens.hover_surface),
        ] {
            let ratio = contrast_ratio(tokens.text_primary, surface);
            assert!(
                ratio >= 4.5,
                "{label}: text_primary contrast {ratio:.2} on {name} must be >= 4.5"
            );
        }

        assert!(
            contrast_ratio(tokens.text_on_accent, tokens.accent) >= 4.5,
            "{label}: text_on_accent must contrast with accent"
        );
        assert!(
            contrast_ratio(tokens.border_focus, tokens.panel_bg) >= 3.0,
            "{label}: focus border must contrast with panel_bg"
        );
        assert!(
            contrast_ratio(tokens.focus_ring, tokens.panel_bg) >= 3.0,
            "{label}: focus ring must contrast with panel_bg"
        );
        assert!(
            contrast_ratio(tokens.text_disabled, tokens.disabled_bg) >= 3.0,
            "{label}: text_disabled must contrast with disabled_bg"
        );
        assert_ne!(
            tokens.divider, tokens.panel_bg,
            "{label}: divider must separate surfaces"
        );
    }

    #[test]
    fn obsidian_exact_tokens() {
        let theme = Theme::Custom(default_theme().into());
        let tokens = UiTokens::from_theme(&theme);

        assert!(tokens.is_dark);
        assert_eq!(color_to_hex(tokens.app_bg), OBSIDIAN_APP_BG);
        assert_eq!(color_to_hex(tokens.panel_bg), OBSIDIAN_PANEL_SURFACE);
        assert_eq!(color_to_hex(tokens.elevated_bg), OBSIDIAN_ELEVATED_SURFACE);
        assert_eq!(color_to_hex(tokens.text_primary), OBSIDIAN_TEXT_PRIMARY);
        assert_eq!(color_to_hex(tokens.accent), OBSIDIAN_ACCENT);
        assert_eq!(color_to_hex(tokens.positive), OBSIDIAN_POSITIVE);
        assert_eq!(color_to_hex(tokens.negative), OBSIDIAN_NEGATIVE);
        assert_eq!(color_to_hex(tokens.highlight), OBSIDIAN_HIGHLIGHT);
        assert_eq!(tokens.header_bg, tokens.panel_bg);
        assert_eq!(tokens.overlay_bg, tokens.elevated_bg);
        assert_eq!(tokens.input_bg, tokens.app_bg);
        assert_eq!(tokens.warning, tokens.highlight);
        assert_eq!(tokens.danger, tokens.negative);
        assert_eq!(color_to_hex(tokens.control_bg), "#151F2B");
        assert_eq!(color_to_hex(tokens.control_hover_bg), "#1A2736");
        assert_eq!(color_to_hex(tokens.control_active_bg), "#1E2E40");
        assert_eq!(color_to_hex(tokens.hover_surface), "#1B2935");
        assert_eq!(color_to_hex(tokens.focus_ring), "#51D8D2");
        assert_eq!(color_to_hex(tokens.destructive), "#E16B79");
        assert_eq!(tokens.focus_ring, tokens.accent);
        assert_eq!(tokens.destructive, tokens.negative);
        assert_eq!(
            tokens.destructive_subtle,
            mix_color(tokens.destructive, tokens.panel_bg, 0.18)
        );
        assert_eq!(tokens.divider, tokens.border_subtle);
        assert_eq!(tokens.disabled_bg, tokens.app_bg);
    }

    #[test]
    fn from_palette_matches_from_theme_for_all_predefined_themes() {
        let themes = data::config::theme::predefined_themes();
        assert_eq!(themes.len(), 24);
        for theme in &themes {
            let palette = theme.palette();
            assert_eq!(
                UiTokens::from_palette(palette),
                UiTokens::from_theme(theme),
                "{theme}"
            );
        }
        assert_eq!(
            UiTokens::from_palette(classic_theme().palette()),
            UiTokens::from_theme(&classic_theme())
        );
        assert_eq!(
            UiTokens::from_palette(custom_theme().palette()),
            UiTokens::from_theme(&custom_theme())
        );
    }

    #[test]
    fn contrast_invariants_hold_for_all_predefined_themes() {
        let themes = data::config::theme::predefined_themes();
        assert_eq!(themes.len(), 24);
        for theme in &themes {
            let label = theme.to_string();
            assert_readable(theme, &label);
        }
    }

    #[test]
    fn contrast_invariants_hold_for_supported_themes() {
        let obsidian = Theme::Custom(default_theme().into());
        let classic = classic_theme();
        assert_readable(&obsidian, "FlowDepth Obsidian");
        assert_readable(&classic, "Flowsurface Classic");
        assert_readable(&Theme::Light, "Light");
        assert_readable(&Theme::Dark, "Dark");
        assert_readable(&Theme::TokyoNight, "TokyoNight");
        assert_readable(&custom_theme(), "Custom");

        assert!(!UiTokens::from_theme(&Theme::Light).is_dark);
        assert!(UiTokens::from_theme(&obsidian).is_dark);
        assert!(UiTokens::from_theme(&classic).is_dark);
        assert!(UiTokens::from_theme(&Theme::Dark).is_dark);
        assert!(UiTokens::from_theme(&Theme::TokyoNight).is_dark);
        assert!(UiTokens::from_theme(&custom_theme()).is_dark);
    }

    #[test]
    fn metrics_are_compact_and_ordered() {
        assert_eq!(spacing::XXS, 2.0);
        assert_eq!(spacing::XS, 4.0);
        assert_eq!(spacing::SM, 8.0);
        assert_eq!(spacing::MD, 12.0);
        assert_eq!(spacing::LG, 16.0);
        assert_eq!(radius::XS, 2.0);
        assert_eq!(radius::SM, 3.0);
        assert_eq!(radius::MD, 4.0);
        assert_eq!(radius::LG, 6.0);
        assert_eq!(sizing::HEADER_HEIGHT, 44.0);
        assert_eq!(sizing::STATUS_BAR_HEIGHT, 30.0);
        assert_eq!(sizing::NAV_RAIL_WIDTH, 44.0);
        assert_eq!(sizing::PANE_HEADER_HEIGHT, 32.0);
        assert_eq!(sizing::CONTROL_SM, 24.0);
        assert_eq!(sizing::CONTROL_MD, 28.0);
        assert_eq!(sizing::CONTROL_LG, 32.0);
        assert_eq!(sizing::ICON_XS, 12);
        assert_eq!(sizing::ICON_SM, 14);
        assert_eq!(sizing::ICON_MD, 16);
        assert_eq!(sizing::ICON_LG, 18);
        assert_eq!(sizing::PANE_GAP, 8.0);
    }
}
