use crate::{
    Message as AppMessage,
    style::{self, UiTokens, text_size},
};
use data::MotionPreference;
use data::config::theme::{mix_color, predefined_themes};
use iced::{
    Alignment, Element, Length, Theme,
    widget::{button, column, container, row, text},
};

use super::{
    CONTENT_MAX_WIDTH, CONTENT_OUTER_PADDING, GalleryNavAction, SECTION_CARD_PADDING,
    SettingsPageContext, badge, section_card,
};

const THEME_GALLERY_GAP: f32 = 10.0;
const THEME_GALLERY_CARD_HEIGHT: f32 = 90.0;
const THEME_GALLERY_CARD_PADDING: f32 = 12.0;
const THEME_GALLERY_SWATCH_HEIGHT: f32 = 26.0;
const THEME_GALLERY_MIN_THREE_COLUMNS_WIDTH: f32 = 660.0;
const THEME_GALLERY_MIN_TWO_COLUMNS_WIDTH: f32 = 420.0;
const CHROME_NAV_RAIL_WIDTH: f32 = 44.0;
const CHROME_NAV_GAP_PADDING: f32 = 24.0;
const SETTINGS_NAV_WIDTH: f32 = 241.0;

pub fn theme_gallery_columns(available_width: f32) -> usize {
    if available_width >= THEME_GALLERY_MIN_THREE_COLUMNS_WIDTH {
        3
    } else if available_width >= THEME_GALLERY_MIN_TWO_COLUMNS_WIDTH {
        2
    } else {
        1
    }
}

pub fn theme_gallery_columns_for_window(window_width: f32) -> usize {
    let available_width = (window_width
        - CHROME_NAV_RAIL_WIDTH
        - CHROME_NAV_GAP_PADDING
        - SETTINGS_NAV_WIDTH
        - CONTENT_OUTER_PADDING
        - SECTION_CARD_PADDING)
        .clamp(0.0, CONTENT_MAX_WIDTH - SECTION_CARD_PADDING);
    theme_gallery_columns(available_width)
}

pub fn move_gallery_focus(
    current: Option<usize>,
    active_index: usize,
    count: usize,
    columns: usize,
    action: GalleryNavAction,
) -> usize {
    if count == 0 {
        return 0;
    }

    let columns = columns.max(1);
    let last = count - 1;
    let active = active_index.min(last);

    let Some(current) = current else {
        return match action {
            GalleryNavAction::Left
            | GalleryNavAction::Right
            | GalleryNavAction::Up
            | GalleryNavAction::Down => active,
            GalleryNavAction::Next | GalleryNavAction::First => 0,
            GalleryNavAction::Prev | GalleryNavAction::Last => last,
        };
    };

    let current = current.min(last);
    match action {
        GalleryNavAction::Left => current.saturating_sub(1),
        GalleryNavAction::Right => (current + 1).min(last),
        GalleryNavAction::Up => current.saturating_sub(columns),
        GalleryNavAction::Down => (current + columns).min(last),
        GalleryNavAction::Next => (current + 1) % count,
        GalleryNavAction::Prev => {
            if current == 0 {
                last
            } else {
                current - 1
            }
        }
        GalleryNavAction::First => 0,
        GalleryNavAction::Last => last,
    }
}

pub fn theme_preview_swatches(theme: &Theme) -> [iced::Color; 8] {
    let tokens = UiTokens::from_theme(theme);
    [
        tokens.app_bg,
        tokens.panel_bg,
        tokens.elevated_bg,
        tokens.text_primary,
        tokens.accent,
        tokens.positive,
        tokens.negative,
        tokens.highlight,
    ]
}

pub(super) fn appearance_sections<'a>(
    ctx: &SettingsPageContext<'a>,
    columns: usize,
) -> Vec<Element<'a, AppMessage>> {
    let gallery = theme_gallery(ctx, columns);
    let motion = motion_section(ctx, columns);

    vec![
        section_card(
            "Application theme",
            "Select a theme to update the application shell, settings, and chart surfaces.",
            vec![gallery],
        ),
        motion,
    ]
}

fn motion_section<'a>(ctx: &SettingsPageContext<'a>, columns: usize) -> Element<'a, AppMessage> {
    let selected = ctx.motion.preference;
    let cards = MotionPreference::ALL
        .into_iter()
        .map(|preference| motion_option_card(preference, preference == selected))
        .collect::<Vec<_>>();
    let options: Element<'a, AppMessage> = if columns >= 3 {
        let mut row = row![]
            .spacing(THEME_GALLERY_GAP)
            .width(Length::Fill)
            .align_y(Alignment::Start);
        for card in cards {
            row = row.push(card);
        }
        row.into()
    } else {
        let mut column = column![].spacing(THEME_GALLERY_GAP).width(Length::Fill);
        for card in cards {
            column = column.push(card);
        }
        column.into()
    };

    let note = if ctx.os_reduced_motion {
        "Reduced motion is currently detected in your operating system settings. Choose Standard to override it."
    } else {
        "FlowDepth follows your operating system's reduced-motion setting when no option is chosen. Disabled removes decorative animations while live market data stays unaffected."
    };
    let content = column![
        options,
        text(note)
            .size(text_size::SMALL)
            .style(style::secondary_text)
            .wrapping(iced::widget::text::Wrapping::Word),
    ]
    .spacing(10.0)
    .width(Length::Fill);

    section_card(
        "Motion & Animations",
        "Choose how FlowDepth animates interface and mascot surfaces.",
        vec![content.into()],
    )
}

fn motion_option_card<'a>(
    preference: MotionPreference,
    is_selected: bool,
) -> Element<'a, AppMessage> {
    let mut title_row = row![
        text(preference.label())
            .size(text_size::BODY)
            .font(style::UI_FONT_SEMIBOLD)
            .style(style::title_text),
        iced::widget::space::horizontal(),
    ]
    .spacing(6.0)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if preference == MotionPreference::Standard {
        title_row = title_row.push(badge("Default", style::controls::BadgeTone::Neutral));
    }
    if is_selected {
        title_row = title_row.push(style::icons::ui_icon_styled(
            style::icons::UiIcon::CheckCircle,
            16,
            |theme| UiTokens::from_theme(theme).accent,
        ));
    }

    let description = text(preference.description())
        .size(text_size::SMALL)
        .style(style::secondary_text)
        .wrapping(iced::widget::text::Wrapping::Word)
        .width(Length::Fill);
    let content = column![title_row, description]
        .spacing(8.0)
        .width(Length::Fill);

    button(content)
        .width(Length::Fill)
        .height(Length::Shrink)
        .padding(THEME_GALLERY_CARD_PADDING)
        .style(move |app_theme: &Theme, status| {
            style::controls::theme_gallery_card(app_theme, status, is_selected, false)
        })
        .on_press(AppMessage::SetMotionPreference(preference))
        .into()
}

fn theme_gallery<'a>(ctx: &SettingsPageContext<'a>, columns: usize) -> Element<'a, AppMessage> {
    let columns = columns.max(1);
    let themes = predefined_themes();
    let focused_index = ctx.state.focused_theme_index;
    let mut grid = column![].spacing(THEME_GALLERY_GAP).width(Length::Fill);

    for (row_index, row_themes) in themes.chunks(columns).enumerate() {
        let mut grid_row = row![]
            .spacing(THEME_GALLERY_GAP)
            .width(Length::Fill)
            .align_y(Alignment::Start);
        for (column_index, theme) in row_themes.iter().enumerate() {
            let index = row_index * columns + column_index;
            let is_selected = theme == ctx.current_theme;
            let is_focused = focused_index == Some(index);
            grid_row = grid_row.push(theme_gallery_card(theme.clone(), is_selected, is_focused));
        }
        for _ in row_themes.len()..columns {
            grid_row = grid_row.push(iced::widget::Space::new().width(Length::Fill));
        }
        grid = grid.push(grid_row);
    }

    grid.into()
}

fn theme_gallery_card<'a>(
    theme: Theme,
    is_selected: bool,
    is_focused: bool,
) -> Element<'a, AppMessage> {
    let preview_tokens = UiTokens::from_theme(&theme);
    let swatches = theme_preview_swatches(&theme);

    let mut top_row = row![
        text(theme.to_string())
            .size(text_size::BODY)
            .font(style::UI_FONT_SEMIBOLD)
            .wrapping(iced::widget::text::Wrapping::None)
            .style(style::title_text),
        iced::widget::space::horizontal(),
    ]
    .spacing(6.0)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if is_selected {
        top_row = top_row.push(
            row![
                badge("Active", style::controls::BadgeTone::Accent),
                style::icons::ui_icon_styled(style::icons::UiIcon::CheckCircle, 16, |theme| {
                    UiTokens::from_theme(theme).accent
                }),
            ]
            .spacing(6.0)
            .align_y(Alignment::Center),
        );
    }

    let mut preview_row = row![].spacing(4.0).width(Length::Fill);
    for swatch in swatches {
        let border_color = mix_color(preview_tokens.text_primary, swatch, 0.14);
        preview_row = preview_row.push(
            container(iced::widget::Space::new())
                .width(Length::Fill)
                .height(Length::Fixed(THEME_GALLERY_SWATCH_HEIGHT))
                .style(move |_: &Theme| container::Style {
                    background: Some(swatch.into()),
                    border: iced::Border {
                        radius: style::radius::SM.into(),
                        width: 1.0,
                        color: border_color,
                    },
                    ..container::Style::default()
                }),
        );
    }

    let content = column![top_row, iced::widget::space::vertical(), preview_row,]
        .spacing(8.0)
        .width(Length::Fill)
        .height(Length::Fill);

    button(content)
        .width(Length::Fill)
        .height(Length::Fixed(THEME_GALLERY_CARD_HEIGHT))
        .padding(THEME_GALLERY_CARD_PADDING)
        .style(move |app_theme: &Theme, status| {
            style::controls::theme_gallery_card(app_theme, status, is_selected, is_focused)
        })
        .on_press(AppMessage::ThemeSelected(theme))
        .into()
}
