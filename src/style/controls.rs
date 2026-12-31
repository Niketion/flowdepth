//! Reusable Obsidian control style primitives.
//!
//! All styles derive their colors from [`UiTokens::from_theme`] so they stay
//! coherent across FlowDepth Obsidian, Flowsurface Classic, and built-in themes.

use crate::style::{UiTokens, radius};
use data::config::theme::mix_color;
use iced::{
    Background, Border, Color, Shadow, Theme, Vector,
    widget::{
        button, checkbox as checkbox_widget, container, overlay::menu,
        pick_list as pick_list_widget, text_input as text_input_widget, toggler as toggler_widget,
    },
};

fn outline(radius_value: f32, color: Color) -> Border {
    Border {
        radius: radius_value.into(),
        width: 1.0,
        color,
    }
}

fn fill(color: Option<Color>) -> Option<Background> {
    color.map(Background::Color)
}

// Buttons

pub fn standard_button(theme: &Theme, status: button::Status) -> button::Style {
    let tokens = UiTokens::from_theme(theme);

    let (text_color, background, border_color) = match status {
        button::Status::Active => (
            tokens.text_primary,
            tokens.control_bg,
            tokens.border_default,
        ),
        button::Status::Hovered => (
            tokens.text_primary,
            tokens.control_hover_bg,
            tokens.border_strong,
        ),
        button::Status::Pressed => (
            tokens.text_primary,
            tokens.control_active_bg,
            tokens.border_strong,
        ),
        button::Status::Disabled => (
            tokens.text_disabled,
            tokens.disabled_bg,
            tokens.border_subtle,
        ),
    };

    button::Style {
        text_color,
        background: Some(background.into()),
        border: outline(radius::MD, border_color),
        ..Default::default()
    }
}

pub fn primary_button(theme: &Theme, status: button::Status) -> button::Style {
    let tokens = UiTokens::from_theme(theme);

    let (text_color, background, border_color) = match status {
        button::Status::Active => (tokens.text_primary, tokens.accent_subtle, tokens.accent),
        button::Status::Hovered => (
            tokens.text_primary,
            tokens.selection_bg,
            tokens.accent_hover,
        ),
        button::Status::Pressed => (
            tokens.text_primary,
            tokens.selection_bg,
            tokens.accent_pressed,
        ),
        button::Status::Disabled => (
            tokens.text_disabled,
            tokens.disabled_bg,
            tokens.border_subtle,
        ),
    };

    button::Style {
        text_color,
        background: Some(background.into()),
        border: outline(radius::MD, border_color),
        ..Default::default()
    }
}

pub fn ghost_button(theme: &Theme, status: button::Status, is_selected: bool) -> button::Style {
    let tokens = UiTokens::from_theme(theme);

    let (text_color, background, border_color) = if is_selected {
        match status {
            button::Status::Active => (
                tokens.accent,
                Some(tokens.accent_subtle),
                Color::TRANSPARENT,
            ),
            button::Status::Hovered => (
                tokens.accent_hover,
                Some(tokens.selection_bg),
                tokens.accent.scale_alpha(0.55),
            ),
            button::Status::Pressed => (
                tokens.accent_pressed,
                Some(tokens.accent_subtle),
                tokens.accent_pressed,
            ),
            button::Status::Disabled => (
                tokens.text_muted,
                Some(tokens.accent_subtle.scale_alpha(0.5)),
                tokens.accent.scale_alpha(0.4),
            ),
        }
    } else {
        match status {
            button::Status::Active => (tokens.text_secondary, None, Color::TRANSPARENT),
            button::Status::Hovered => (
                tokens.text_primary,
                Some(tokens.hover_surface),
                Color::TRANSPARENT,
            ),
            button::Status::Pressed => (
                tokens.text_primary,
                Some(tokens.control_active_bg),
                Color::TRANSPARENT,
            ),
            button::Status::Disabled => (tokens.text_disabled, None, Color::TRANSPARENT),
        }
    };

    button::Style {
        text_color,
        background: fill(background),
        border: outline(radius::MD, border_color),
        ..Default::default()
    }
}

pub fn icon_button(theme: &Theme, status: button::Status, is_active: bool) -> button::Style {
    let tokens = UiTokens::from_theme(theme);

    let (text_color, background, border_color) = if is_active {
        match status {
            button::Status::Active => (
                tokens.accent,
                Some(tokens.accent_subtle),
                tokens.accent.scale_alpha(0.55),
            ),
            button::Status::Hovered => (
                tokens.accent_hover,
                Some(tokens.selection_bg),
                tokens.accent_hover.scale_alpha(0.75),
            ),
            button::Status::Pressed => (
                tokens.accent_pressed,
                Some(tokens.accent_subtle),
                tokens.accent_pressed,
            ),
            button::Status::Disabled => (
                tokens.text_muted,
                Some(tokens.accent_subtle.scale_alpha(0.5)),
                tokens.accent.scale_alpha(0.4),
            ),
        }
    } else {
        match status {
            button::Status::Active => (tokens.text_muted, None, Color::TRANSPARENT),
            button::Status::Hovered => (
                tokens.text_primary,
                Some(tokens.hover_surface),
                Color::TRANSPARENT,
            ),
            button::Status::Pressed => (
                tokens.text_primary,
                Some(tokens.accent_subtle),
                Color::TRANSPARENT,
            ),
            button::Status::Disabled => (tokens.text_disabled, None, Color::TRANSPARENT),
        }
    };

    button::Style {
        text_color,
        background: fill(background),
        border: outline(radius::SM, border_color),
        ..Default::default()
    }
}

pub fn danger_button(theme: &Theme, status: button::Status) -> button::Style {
    let tokens = UiTokens::from_theme(theme);

    let (text_color, background, border_color) = match status {
        button::Status::Active => (tokens.destructive, None, tokens.destructive),
        button::Status::Hovered => (
            tokens.destructive,
            Some(tokens.destructive_subtle),
            tokens.destructive,
        ),
        button::Status::Pressed => (
            tokens.destructive,
            Some(tokens.destructive_subtle),
            tokens.destructive,
        ),
        button::Status::Disabled => (tokens.text_disabled, None, tokens.border_subtle),
    };

    button::Style {
        text_color,
        background: fill(background),
        border: outline(radius::MD, border_color),
        ..Default::default()
    }
}

pub fn chip_button(theme: &Theme, status: button::Status, is_selected: bool) -> button::Style {
    let tokens = UiTokens::from_theme(theme);

    let (text_color, background, border_color) = if is_selected {
        match status {
            button::Status::Active => (tokens.accent, tokens.accent_subtle, tokens.accent),
            button::Status::Hovered => (
                tokens.accent_hover,
                tokens.selection_bg,
                tokens.accent_hover,
            ),
            button::Status::Pressed => (
                tokens.accent_pressed,
                tokens.accent_subtle,
                tokens.accent_pressed,
            ),
            button::Status::Disabled => (
                tokens.text_muted,
                tokens.accent_subtle.scale_alpha(0.5),
                tokens.accent.scale_alpha(0.4),
            ),
        }
    } else {
        match status {
            button::Status::Active => (
                tokens.text_secondary,
                tokens.control_bg,
                tokens.border_default,
            ),
            button::Status::Hovered => (
                tokens.text_primary,
                tokens.control_hover_bg,
                tokens.border_strong,
            ),
            button::Status::Pressed => (
                tokens.text_primary,
                tokens.control_active_bg,
                tokens.border_strong,
            ),
            button::Status::Disabled => (
                tokens.text_disabled,
                tokens.disabled_bg,
                tokens.border_subtle,
            ),
        }
    };

    button::Style {
        text_color,
        background: Some(background.into()),
        border: outline(radius::MD, border_color),
        ..Default::default()
    }
}

pub fn segmented_button(theme: &Theme, status: button::Status, is_selected: bool) -> button::Style {
    let tokens = UiTokens::from_theme(theme);

    let (text_color, background, border_color) = if is_selected {
        match status {
            button::Status::Active => (tokens.accent, tokens.accent_subtle, tokens.accent),
            button::Status::Hovered => (
                tokens.accent_hover,
                tokens.selection_bg,
                tokens.accent_hover,
            ),
            button::Status::Pressed => (
                tokens.accent_pressed,
                tokens.selection_bg,
                tokens.accent_pressed,
            ),
            button::Status::Disabled => (
                tokens.text_muted,
                tokens.accent_subtle.scale_alpha(0.5),
                tokens.accent.scale_alpha(0.4),
            ),
        }
    } else {
        match status {
            button::Status::Active => (
                tokens.text_secondary,
                tokens.control_bg,
                tokens.border_default,
            ),
            button::Status::Hovered => (
                tokens.text_primary,
                tokens.control_hover_bg,
                tokens.border_strong,
            ),
            button::Status::Pressed => (
                tokens.text_primary,
                tokens.control_active_bg,
                tokens.border_strong,
            ),
            button::Status::Disabled => (
                tokens.text_disabled,
                tokens.disabled_bg,
                tokens.border_subtle,
            ),
        }
    };

    button::Style {
        text_color,
        background: Some(background.into()),
        border: outline(radius::SM, border_color),
        ..Default::default()
    }
}

pub fn theme_gallery_card(
    theme: &Theme,
    status: button::Status,
    is_selected: bool,
    is_focused: bool,
) -> button::Style {
    let tokens = UiTokens::from_theme(theme);

    let (background, border_color) = if is_selected {
        let (background, border_color) = match status {
            button::Status::Active => (
                mix_color(tokens.accent, tokens.control_bg, 0.10),
                tokens.accent,
            ),
            button::Status::Hovered => (
                mix_color(tokens.accent, tokens.control_bg, 0.14),
                tokens.accent_hover,
            ),
            button::Status::Pressed => (tokens.accent_subtle, tokens.accent_pressed),
            button::Status::Disabled => (
                mix_color(tokens.accent, tokens.disabled_bg, 0.10),
                tokens.accent.scale_alpha(0.45),
            ),
        };
        (
            background,
            if is_focused {
                tokens.focus_ring
            } else {
                border_color
            },
        )
    } else {
        let (background, border_color) = match status {
            button::Status::Active => (tokens.control_bg, tokens.border_default),
            button::Status::Hovered => (tokens.control_hover_bg, tokens.border_strong),
            button::Status::Pressed => (tokens.control_active_bg, tokens.border_strong),
            button::Status::Disabled => (tokens.disabled_bg, tokens.border_subtle),
        };
        (
            background,
            if is_focused {
                tokens.focus_ring
            } else {
                border_color
            },
        )
    };

    let text_color = match status {
        button::Status::Disabled => tokens.text_disabled,
        _ => tokens.text_primary,
    };

    button::Style {
        text_color,
        background: Some(background.into()),
        border: Border {
            radius: radius::LG.into(),
            width: if is_focused { 2.0 } else { 1.0 },
            color: border_color,
        },
        ..Default::default()
    }
}

pub fn template_gallery_card(
    theme: &Theme,
    status: button::Status,
    is_selected: bool,
) -> button::Style {
    theme_gallery_card(theme, status, is_selected, false)
}

pub fn nav_item_button(theme: &Theme, status: button::Status, is_selected: bool) -> button::Style {
    let tokens = UiTokens::from_theme(theme);

    let (text_color, background, border_color) = if is_selected {
        match status {
            button::Status::Active => (
                tokens.accent,
                Some(tokens.accent_subtle),
                Color::TRANSPARENT,
            ),
            button::Status::Hovered => (
                tokens.accent_hover,
                Some(tokens.selection_bg),
                tokens.accent.scale_alpha(0.45),
            ),
            button::Status::Pressed => (
                tokens.accent_pressed,
                Some(tokens.accent_subtle),
                tokens.accent.scale_alpha(0.45),
            ),
            button::Status::Disabled => (
                tokens.text_muted,
                Some(tokens.accent_subtle.scale_alpha(0.5)),
                Color::TRANSPARENT,
            ),
        }
    } else {
        match status {
            button::Status::Active => (tokens.text_secondary, None, Color::TRANSPARENT),
            button::Status::Hovered => (
                tokens.text_primary,
                Some(tokens.hover_surface),
                Color::TRANSPARENT,
            ),
            button::Status::Pressed => (
                tokens.text_primary,
                Some(tokens.control_active_bg),
                Color::TRANSPARENT,
            ),
            button::Status::Disabled => (tokens.text_disabled, None, Color::TRANSPARENT),
        }
    };

    button::Style {
        text_color,
        background: fill(background),
        border: outline(radius::MD, border_color),
        ..Default::default()
    }
}

// Inputs and dropdowns

pub fn text_input(theme: &Theme, status: text_input_widget::Status) -> text_input_widget::Style {
    let tokens = UiTokens::from_theme(theme);

    let (background, border_color, placeholder, value) = match status {
        text_input_widget::Status::Active => (
            tokens.input_bg,
            tokens.border_default,
            tokens.text_muted,
            tokens.text_primary,
        ),
        text_input_widget::Status::Hovered => (
            tokens.input_bg,
            tokens.border_strong,
            tokens.text_muted,
            tokens.text_primary,
        ),
        text_input_widget::Status::Focused { .. } => (
            tokens.input_bg,
            tokens.focus_ring,
            tokens.text_muted,
            tokens.text_primary,
        ),
        text_input_widget::Status::Disabled => (
            tokens.disabled_bg,
            tokens.border_subtle,
            tokens.text_disabled,
            tokens.text_disabled,
        ),
    };

    text_input_widget::Style {
        background: background.into(),
        border: outline(radius::MD, border_color),
        placeholder,
        value,
        selection: tokens.selection_bg,
    }
}

pub fn search_input(theme: &Theme, status: text_input_widget::Status) -> text_input_widget::Style {
    let tokens = UiTokens::from_theme(theme);

    let (background, border_color, placeholder, value) = match status {
        text_input_widget::Status::Active => (
            tokens.app_bg,
            tokens.border_default,
            tokens.text_muted,
            tokens.text_primary,
        ),
        text_input_widget::Status::Hovered => (
            tokens.app_bg,
            tokens.border_strong,
            tokens.text_muted,
            tokens.text_primary,
        ),
        text_input_widget::Status::Focused { .. } => (
            tokens.app_bg,
            tokens.focus_ring,
            tokens.text_muted,
            tokens.text_primary,
        ),
        text_input_widget::Status::Disabled => (
            tokens.disabled_bg,
            tokens.border_subtle,
            tokens.text_disabled,
            tokens.text_disabled,
        ),
    };

    text_input_widget::Style {
        background: background.into(),
        border: outline(radius::MD, border_color),
        placeholder,
        value,
        selection: tokens.selection_bg,
    }
}

pub fn pick_list(theme: &Theme, status: pick_list_widget::Status) -> pick_list_widget::Style {
    let tokens = UiTokens::from_theme(theme);

    let (text_color, placeholder_color, handle_color, background, border_color) = match status {
        pick_list_widget::Status::Active => (
            tokens.text_primary,
            tokens.text_muted,
            tokens.text_muted,
            tokens.control_bg,
            tokens.border_default,
        ),
        pick_list_widget::Status::Hovered => (
            tokens.text_primary,
            tokens.text_muted,
            tokens.text_secondary,
            tokens.control_hover_bg,
            tokens.border_strong,
        ),
        pick_list_widget::Status::Opened { .. } => (
            tokens.text_primary,
            tokens.text_muted,
            tokens.accent,
            tokens.control_bg,
            tokens.focus_ring,
        ),
        pick_list_widget::Status::Disabled => (
            tokens.text_disabled,
            tokens.text_disabled,
            tokens.text_disabled,
            tokens.disabled_bg,
            tokens.border_subtle,
        ),
    };

    pick_list_widget::Style {
        text_color,
        placeholder_color,
        handle_color,
        background: background.into(),
        border: outline(radius::MD, border_color),
    }
}

pub fn pick_list_menu(theme: &Theme) -> menu::Style {
    let tokens = UiTokens::from_theme(theme);

    menu::Style {
        background: tokens.overlay_bg.into(),
        border: outline(radius::MD, tokens.border_strong),
        text_color: tokens.text_primary,
        selected_text_color: tokens.text_primary,
        selected_background: tokens.selection_bg.into(),
        shadow: Shadow {
            color: Color::BLACK.scale_alpha(if tokens.is_dark { 0.35 } else { 0.15 }),
            offset: Vector { x: 0.0, y: 4.0 },
            blur_radius: 12.0,
        },
    }
}

// Toggles

pub fn checkbox(theme: &Theme, status: checkbox_widget::Status) -> checkbox_widget::Style {
    let tokens = UiTokens::from_theme(theme);

    let (background, border_color, icon_color, text_color) = match status {
        checkbox_widget::Status::Active { is_checked: false } => (
            tokens.input_bg,
            tokens.border_default,
            tokens.text_on_accent,
            tokens.text_primary,
        ),
        checkbox_widget::Status::Active { is_checked: true } => (
            tokens.accent_subtle,
            tokens.accent,
            tokens.accent,
            tokens.text_primary,
        ),
        checkbox_widget::Status::Hovered { is_checked: false } => (
            tokens.control_hover_bg,
            tokens.border_strong,
            tokens.text_on_accent,
            tokens.text_primary,
        ),
        checkbox_widget::Status::Hovered { is_checked: true } => (
            tokens.selection_bg,
            tokens.accent_hover,
            tokens.accent_hover,
            tokens.text_primary,
        ),
        checkbox_widget::Status::Disabled { is_checked: false } => (
            tokens.disabled_bg,
            tokens.border_subtle,
            tokens.text_disabled,
            tokens.text_disabled,
        ),
        checkbox_widget::Status::Disabled { is_checked: true } => (
            tokens.accent_subtle.scale_alpha(0.5),
            tokens.accent.scale_alpha(0.45),
            tokens.text_disabled,
            tokens.text_disabled,
        ),
    };

    checkbox_widget::Style {
        background: background.into(),
        icon_color,
        border: outline(radius::SM, border_color),
        text_color: Some(text_color),
    }
}

pub fn toggler(theme: &Theme, status: toggler_widget::Status) -> toggler_widget::Style {
    let tokens = UiTokens::from_theme(theme);

    let (background, border_color, thumb, text_color) = match status {
        toggler_widget::Status::Active { is_toggled: false } => (
            tokens.control_bg,
            tokens.border_strong,
            tokens.text_secondary,
            tokens.text_primary,
        ),
        toggler_widget::Status::Active { is_toggled: true } => (
            tokens.accent,
            tokens.accent,
            tokens.text_on_accent,
            tokens.text_primary,
        ),
        toggler_widget::Status::Hovered { is_toggled: false } => (
            tokens.control_hover_bg,
            tokens.border_strong,
            tokens.text_primary,
            tokens.text_primary,
        ),
        toggler_widget::Status::Hovered { is_toggled: true } => (
            tokens.accent_hover,
            tokens.accent_hover,
            tokens.text_on_accent,
            tokens.text_primary,
        ),
        toggler_widget::Status::Disabled { is_toggled: false } => (
            tokens.disabled_bg,
            tokens.border_subtle,
            tokens.text_disabled,
            tokens.text_disabled,
        ),
        toggler_widget::Status::Disabled { is_toggled: true } => (
            tokens.accent.scale_alpha(0.45),
            tokens.accent.scale_alpha(0.45),
            tokens.text_on_accent.scale_alpha(0.6),
            tokens.text_disabled,
        ),
    };

    toggler_widget::Style {
        background: background.into(),
        background_border_width: 1.0,
        background_border_color: border_color,
        foreground: thumb.into(),
        foreground_border_width: 0.0,
        foreground_border_color: Color::TRANSPARENT,
        text_color: Some(text_color),
        border_radius: None,
        padding_ratio: 0.1,
    }
}

// Containers and helpers

pub fn card(theme: &Theme) -> container::Style {
    let tokens = UiTokens::from_theme(theme);

    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(tokens.panel_bg.into()),
        border: outline(radius::LG, tokens.border_default),
        ..Default::default()
    }
}

pub fn elevated_card(theme: &Theme) -> container::Style {
    let tokens = UiTokens::from_theme(theme);

    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(tokens.elevated_bg.into()),
        border: outline(radius::LG, tokens.border_strong),
        shadow: Shadow {
            color: Color::BLACK.scale_alpha(if tokens.is_dark { 0.30 } else { 0.12 }),
            offset: Vector { x: 0.0, y: 4.0 },
            blur_radius: 16.0,
        },
        ..Default::default()
    }
}

pub fn section_card(theme: &Theme) -> container::Style {
    let tokens = UiTokens::from_theme(theme);

    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(tokens.panel_bg.into()),
        border: outline(radius::MD, tokens.border_default),
        ..Default::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeTone {
    Neutral,
    Accent,
    Positive,
    Negative,
    Highlight,
}

pub fn badge(theme: &Theme, tone: BadgeTone) -> container::Style {
    let tokens = UiTokens::from_theme(theme);

    let (background, border_color, text_color) = match tone {
        BadgeTone::Neutral => (
            tokens.hover_surface,
            tokens.border_default,
            tokens.text_secondary,
        ),
        BadgeTone::Accent => (
            tokens.accent_subtle,
            tokens.accent.scale_alpha(0.5),
            tokens.accent,
        ),
        BadgeTone::Positive => (
            tokens.positive_subtle,
            tokens.positive.scale_alpha(0.5),
            tokens.positive,
        ),
        BadgeTone::Negative => (
            tokens.negative_subtle,
            tokens.negative.scale_alpha(0.5),
            tokens.negative,
        ),
        BadgeTone::Highlight => (
            tokens.highlight_subtle,
            tokens.highlight.scale_alpha(0.5),
            tokens.highlight,
        ),
    };

    container::Style {
        text_color: Some(text_color),
        background: Some(background.into()),
        border: outline(radius::SM, border_color),
        ..Default::default()
    }
}

/// Style for a circular status dot container sized to `size` logical pixels.
pub fn status_dot(color: Color, size: f32) -> container::Style {
    container::Style {
        background: Some(color.into()),
        border: Border {
            radius: (size.max(0.0) / 2.0).into(),
            width: 0.0,
            color: Color::TRANSPARENT,
        },
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use data::config::theme::{default_theme, legacy_flowsurface_theme};
    use iced::widget::{
        button, checkbox::Status as CheckboxStatus, pick_list::Status as PickListStatus,
        text_input::Status as TextInputStatus, toggler::Status as TogglerStatus,
    };

    fn test_themes() -> [(&'static str, Theme); 3] {
        [
            ("FlowDepth Obsidian", Theme::Custom(default_theme().into())),
            (
                "Flowsurface Classic",
                Theme::Custom(legacy_flowsurface_theme().into()),
            ),
            ("Light", Theme::Light),
        ]
    }

    fn bg_color(background: Option<Background>) -> Option<Color> {
        match background {
            Some(Background::Color(color)) => Some(color),
            _ => None,
        }
    }

    const ALL_BUTTON_STATUSES: [button::Status; 4] = [
        button::Status::Active,
        button::Status::Hovered,
        button::Status::Pressed,
        button::Status::Disabled,
    ];

    #[test]
    fn standard_button_never_uses_saturated_accent_fill() {
        for (label, theme) in test_themes() {
            let tokens = UiTokens::from_theme(&theme);
            let saturated = [
                tokens.accent,
                tokens.accent_hover,
                tokens.accent_pressed,
                tokens.selection_bg,
            ];

            for status in ALL_BUTTON_STATUSES {
                let style = standard_button(&theme, status);
                let background = bg_color(style.background)
                    .unwrap_or_else(|| panic!("{label}: standard button must have a fill"));

                for forbidden in saturated {
                    assert_ne!(
                        background, forbidden,
                        "{label}: standard button {status:?} must not use a saturated accent fill"
                    );
                }

                assert_eq!(style.border.radius, radius::MD.into());
                assert_eq!(style.border.width, 1.0);
            }

            let active = standard_button(&theme, button::Status::Active);
            assert_eq!(bg_color(active.background), Some(tokens.control_bg));
            assert_eq!(active.border.color, tokens.border_default);
            assert_eq!(active.text_color, tokens.text_primary);

            let hovered = standard_button(&theme, button::Status::Hovered);
            assert_eq!(bg_color(hovered.background), Some(tokens.control_hover_bg));
            assert_eq!(hovered.border.color, tokens.border_strong);

            let pressed = standard_button(&theme, button::Status::Pressed);
            assert_eq!(bg_color(pressed.background), Some(tokens.control_active_bg));

            let primary = primary_button(&theme, button::Status::Active);
            assert_eq!(bg_color(primary.background), Some(tokens.accent_subtle));
            assert_eq!(primary.border.color, tokens.accent);
            assert_ne!(
                bg_color(primary.background),
                Some(tokens.accent),
                "{label}: primary button must stay accent-tinted, not saturated"
            );

            let danger = danger_button(&theme, button::Status::Active);
            assert_eq!(danger.border.color, tokens.destructive);
            assert_eq!(danger.text_color, tokens.destructive);
            assert_eq!(bg_color(danger.background), None);

            let danger_hovered = danger_button(&theme, button::Status::Hovered);
            assert_eq!(
                bg_color(danger_hovered.background),
                Some(tokens.destructive_subtle)
            );
        }
    }

    #[test]
    fn selected_controls_are_distinct_from_disabled_across_themes() {
        for (label, theme) in test_themes() {
            let tokens = UiTokens::from_theme(&theme);

            let selections: [(&str, button::Style, button::Style); 5] = [
                (
                    "ghost_button",
                    ghost_button(&theme, button::Status::Active, true),
                    ghost_button(&theme, button::Status::Disabled, false),
                ),
                (
                    "icon_button",
                    icon_button(&theme, button::Status::Active, true),
                    icon_button(&theme, button::Status::Disabled, false),
                ),
                (
                    "chip_button",
                    chip_button(&theme, button::Status::Active, true),
                    chip_button(&theme, button::Status::Disabled, false),
                ),
                (
                    "segmented_button",
                    segmented_button(&theme, button::Status::Active, true),
                    segmented_button(&theme, button::Status::Disabled, false),
                ),
                (
                    "nav_item_button",
                    nav_item_button(&theme, button::Status::Active, true),
                    nav_item_button(&theme, button::Status::Disabled, false),
                ),
            ];

            for (name, selected, disabled) in selections {
                assert_eq!(
                    selected.text_color, tokens.accent,
                    "{label}: selected {name} must use accent text"
                );
                assert_eq!(
                    bg_color(selected.background),
                    Some(tokens.accent_subtle),
                    "{label}: selected {name} must use accent_subtle fill"
                );
                assert_ne!(
                    selected.text_color, tokens.text_disabled,
                    "{label}: selected {name} must never look disabled"
                );
                assert_ne!(
                    bg_color(selected.background),
                    bg_color(disabled.background),
                    "{label}: selected {name} fill must differ from disabled"
                );
                assert_eq!(
                    disabled.text_color, tokens.text_disabled,
                    "{label}: disabled {name} must use disabled text"
                );
            }

            let checked = checkbox(&theme, CheckboxStatus::Active { is_checked: true });
            let unchecked = checkbox(&theme, CheckboxStatus::Active { is_checked: false });
            let disabled_checkbox =
                checkbox(&theme, CheckboxStatus::Disabled { is_checked: false });

            assert_eq!(
                bg_color(Some(checked.background)),
                Some(tokens.accent_subtle)
            );
            assert_eq!(checked.border.color, tokens.accent);
            assert_eq!(checked.border.radius, radius::SM.into());
            assert_eq!(checked.border.width, 1.0);
            assert_ne!(
                bg_color(Some(checked.background)),
                Some(tokens.accent),
                "{label}: checked checkbox must use a subtle accent fill"
            );
            assert_ne!(
                bg_color(Some(checked.background)),
                bg_color(Some(unchecked.background)),
                "{label}: checked and unchecked checkboxes must differ"
            );
            assert_ne!(
                bg_color(Some(checked.background)),
                bg_color(Some(disabled_checkbox.background)),
                "{label}: checked checkbox must differ from disabled"
            );
            assert_eq!(disabled_checkbox.text_color, Some(tokens.text_disabled));

            let toggled = toggler(&theme, TogglerStatus::Active { is_toggled: true });
            let untoggled = toggler(&theme, TogglerStatus::Active { is_toggled: false });
            let disabled_toggler = toggler(&theme, TogglerStatus::Disabled { is_toggled: false });

            assert_eq!(
                bg_color(Some(untoggled.background)),
                Some(tokens.control_bg)
            );
            assert_eq!(bg_color(Some(toggled.background)), Some(tokens.accent));
            assert_eq!(untoggled.background_border_width, 1.0);
            assert!(
                toggled.border_radius.is_none(),
                "{label}: toggler track must keep a fully rounded shape"
            );
            assert_ne!(
                bg_color(Some(toggled.background)),
                bg_color(Some(disabled_toggler.background)),
                "{label}: toggled track must differ from disabled"
            );
            assert_ne!(
                toggled.text_color, disabled_toggler.text_color,
                "{label}: toggler enabled label must differ from disabled"
            );

            let dropdown = pick_list(&theme, PickListStatus::Active);
            assert_eq!(bg_color(Some(dropdown.background)), Some(tokens.control_bg));
            assert_eq!(dropdown.border.color, tokens.border_default);
            assert_eq!(dropdown.border.radius, radius::MD.into());
            assert_eq!(dropdown.border.width, 1.0);
            assert_eq!(dropdown.text_color, tokens.text_primary);
            assert_eq!(dropdown.handle_color, tokens.text_muted);

            let opened = pick_list(&theme, PickListStatus::Opened { is_hovered: false });
            assert_eq!(opened.border.color, tokens.focus_ring);
            assert_eq!(opened.handle_color, tokens.accent);

            let disabled_dropdown = pick_list(&theme, PickListStatus::Disabled);
            assert_eq!(disabled_dropdown.text_color, tokens.text_disabled);
            assert_ne!(
                bg_color(Some(dropdown.background)),
                bg_color(Some(disabled_dropdown.background))
            );

            let menu_style = pick_list_menu(&theme);
            assert_eq!(
                bg_color(Some(menu_style.background)),
                Some(tokens.overlay_bg)
            );
            assert_eq!(menu_style.border.color, tokens.border_strong);
            assert_eq!(menu_style.border.radius, radius::MD.into());
            assert_eq!(
                bg_color(Some(menu_style.selected_background)),
                Some(tokens.selection_bg),
                "{label}: dropdown hovered option must use selection_bg"
            );

            let input = text_input(&theme, TextInputStatus::Active);
            assert_eq!(bg_color(Some(input.background)), Some(tokens.input_bg));
            assert_eq!(input.border.color, tokens.border_default);
            assert_eq!(input.border.radius, radius::MD.into());
            assert_eq!(
                text_input(&theme, TextInputStatus::Focused { is_hovered: false })
                    .border
                    .color,
                tokens.focus_ring
            );

            let search = search_input(&theme, TextInputStatus::Active);
            assert_eq!(bg_color(Some(search.background)), Some(tokens.app_bg));
            assert_eq!(search.border.color, tokens.border_default);
            assert_eq!(search.border.radius, radius::MD.into());
            assert_eq!(
                search_input(&theme, TextInputStatus::Focused { is_hovered: false })
                    .border
                    .color,
                tokens.focus_ring
            );
        }
    }

    #[test]
    fn theme_gallery_card_uses_neutral_and_accent_tinted_states() {
        for (label, theme) in test_themes() {
            let tokens = UiTokens::from_theme(&theme);
            let saturated = [
                tokens.accent,
                tokens.accent_hover,
                tokens.accent_pressed,
                tokens.selection_bg,
            ];

            let active = theme_gallery_card(&theme, button::Status::Active, false, false);
            assert_eq!(active.border.radius, radius::LG.into());
            assert_eq!(active.border.width, 1.0);
            assert_eq!(bg_color(active.background), Some(tokens.control_bg));
            assert_eq!(active.border.color, tokens.border_default);
            assert_eq!(active.text_color, tokens.text_primary);
            assert_ne!(
                bg_color(active.background),
                Some(tokens.accent),
                "{label}: unselected card must stay neutral"
            );

            let hovered = theme_gallery_card(&theme, button::Status::Hovered, false, false);
            assert_eq!(bg_color(hovered.background), Some(tokens.control_hover_bg));
            assert_eq!(hovered.border.color, tokens.border_strong);

            let pressed = theme_gallery_card(&theme, button::Status::Pressed, false, false);
            assert_eq!(bg_color(pressed.background), Some(tokens.control_active_bg));
            assert_eq!(pressed.border.color, tokens.border_strong);

            let disabled = theme_gallery_card(&theme, button::Status::Disabled, false, false);
            assert_eq!(bg_color(disabled.background), Some(tokens.disabled_bg));
            assert_eq!(disabled.text_color, tokens.text_disabled);

            let selected = theme_gallery_card(&theme, button::Status::Active, true, false);
            let selected_bg = bg_color(selected.background).unwrap();
            assert_eq!(
                selected_bg,
                mix_color(tokens.accent, tokens.control_bg, 0.10),
                "{label}: selected card fill must be a restrained accent tint"
            );
            assert_eq!(selected.border.color, tokens.accent);
            assert_eq!(selected.border.radius, radius::LG.into());
            assert_eq!(selected.border.width, 1.0);
            assert_ne!(selected_bg, selected.border.color);
            for forbidden in saturated {
                assert_ne!(
                    selected_bg, forbidden,
                    "{label}: selected card must not use a saturated accent fill"
                );
            }

            let selected_hovered = theme_gallery_card(&theme, button::Status::Hovered, true, false);
            assert_eq!(
                bg_color(selected_hovered.background),
                Some(mix_color(tokens.accent, tokens.control_bg, 0.14))
            );
            assert_eq!(selected_hovered.border.color, tokens.accent_hover);

            let selected_pressed = theme_gallery_card(&theme, button::Status::Pressed, true, false);
            assert_eq!(
                bg_color(selected_pressed.background),
                Some(tokens.accent_subtle)
            );
            assert_eq!(selected_pressed.border.color, tokens.accent_pressed);

            let unselected_focused =
                theme_gallery_card(&theme, button::Status::Active, false, true);
            assert_eq!(unselected_focused.border.color, tokens.focus_ring);
            assert_eq!(unselected_focused.border.width, 2.0);
            assert_eq!(
                bg_color(unselected_focused.background),
                Some(tokens.control_bg)
            );

            let selected_focused = theme_gallery_card(&theme, button::Status::Active, true, true);
            assert_eq!(selected_focused.border.color, tokens.focus_ring);
            assert_eq!(selected_focused.border.width, 2.0);
            assert_eq!(bg_color(selected_focused.background), Some(selected_bg));
        }
    }

    #[test]
    fn cards_badges_and_status_dots_use_theme_tokens() {
        let theme = Theme::Custom(default_theme().into());
        let tokens = UiTokens::from_theme(&theme);

        let card_style = card(&theme);
        assert_eq!(bg_color(card_style.background), Some(tokens.panel_bg));
        assert_eq!(card_style.border.color, tokens.border_default);
        assert_eq!(card_style.border.radius, radius::LG.into());

        let elevated = elevated_card(&theme);
        assert_eq!(bg_color(elevated.background), Some(tokens.elevated_bg));
        assert_eq!(elevated.border.color, tokens.border_strong);

        let section = section_card(&theme);
        assert_eq!(bg_color(section.background), Some(tokens.panel_bg));
        assert_eq!(section.border.color, tokens.border_default);

        for (tone, background, text_color) in [
            (
                BadgeTone::Neutral,
                tokens.hover_surface,
                tokens.text_secondary,
            ),
            (BadgeTone::Accent, tokens.accent_subtle, tokens.accent),
            (BadgeTone::Positive, tokens.positive_subtle, tokens.positive),
            (BadgeTone::Negative, tokens.negative_subtle, tokens.negative),
            (
                BadgeTone::Highlight,
                tokens.highlight_subtle,
                tokens.highlight,
            ),
        ] {
            let style = badge(&theme, tone);
            assert_eq!(bg_color(style.background), Some(background));
            assert_eq!(style.text_color, Some(text_color));
        }

        let dot = status_dot(tokens.positive, 8.0);
        assert_eq!(bg_color(dot.background), Some(tokens.positive));
        assert_eq!(dot.border.radius, iced::border::Radius::from(4.0));
        assert_eq!(dot.border.width, 0.0);
    }
}
