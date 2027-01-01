use super::geometry::{price_label, sanitize_volume_profile_config, x_label};
use super::{DRAWING_TOOLBAR_WIDTH, Draft, KlineChart};
use crate::chart::{DrawingMessage, Message};
use crate::widget::{color_picker::color_picker, drag_handle, pick_list};
use data::chart::kline::{SessionProfileMode, SessionProfilePlacement, drawing::*};
use iced::widget::{
    button, checkbox, column, container, mouse_area, opaque, row, rule, scrollable, slider, space,
    svg, text, text_input,
};
use iced::{Alignment, Color, Element, Length, Rectangle, Size, Theme};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DrawingRailControlKind {
    Select,
    Category(DrawingToolCategory),
    PinnedFavorite(DrawingTool),
    DrawingsList,
    ToggleVisibility,
    ClearAll,
}

impl DrawingRailControlKind {
    pub(super) fn shows_disclosure_arrow(&self) -> bool {
        matches!(self, Self::Category(_))
    }
}

pub(super) fn category_tooltip_label(category: DrawingToolCategory) -> &'static str {
    match category {
        DrawingToolCategory::LinesAndLevels => "Lines & Levels (tools)",
        DrawingToolCategory::ShapesAndRetracements => "Shapes & Retracements (tools)",
        DrawingToolCategory::VolumeAndRange => "Volume & Range (tools)",
        DrawingToolCategory::Annotations => "Annotations (tools)",
    }
}

pub(super) fn tool_tooltip_label(tool: DrawingTool) -> &'static str {
    match tool {
        DrawingTool::Select => "Select (Esc)",
        _ => tool.label(),
    }
}

pub(super) fn rail_tooltips_suppressed(open_category_menu: Option<DrawingToolCategory>) -> bool {
    open_category_menu.is_some()
}

impl KlineChart {
    pub(in crate::chart::kline) fn drawing_overlay(&self) -> Element<'_, Message> {
        let mut layers: Vec<Element<'_, Message>> = Vec::new();
        if self.drawings.visible
            && self.drawings.drawing_list_open
            && !self.drawings.drawings.is_empty()
        {
            let position = self.drawing_list_screen_position();
            layers.push(
                container(drawing_list(self))
                    .padding(iced::padding::top(position.y).left(position.x))
                    .align_x(Alignment::Start)
                    .align_y(Alignment::Start)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into(),
            );
        }
        if self.drawings.dragging_drawing_list {
            layers.push(
                mouse_area(
                    container(space::horizontal())
                        .width(Length::Fill)
                        .height(Length::Fill),
                )
                .on_move(|position| {
                    Message::Drawing(DrawingMessage::FloatingPanelDragged(position))
                })
                .on_release(Message::Drawing(DrawingMessage::FloatingPanelDragEnded))
                .into(),
            );
        }
        if self.drawings.visible && self.drawings.settings_open && self.drawings.selected.is_some()
        {
            layers.push(
                container(opaque(settings(self)))
                    .padding(8)
                    .align_x(Alignment::End)
                    .align_y(Alignment::Start)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into(),
            );
        }
        if self.drawings.visible
            && let Some(Draft::Text { anchor, value }) = &self.drawings.draft
        {
            let point = self.drawings.text_editor_position.unwrap_or_else(|| {
                self.drawing_screen_point(
                    *anchor,
                    Rectangle::with_size(Size::new(
                        self.chart.bounds.width,
                        self.chart.bounds.height,
                    )),
                )
            });
            let input = text_input("Text", value)
                .id(self.drawings.text_input_id.clone())
                .on_input(|value| Message::Drawing(DrawingMessage::TextChanged(value)))
                .on_submit(Message::Drawing(DrawingMessage::TextCommitted))
                .width(180)
                .size(self.style_for_tool(DrawingTool::Text).text_size);
            layers.push(
                container(opaque(input))
                    .padding(iced::padding::top(point.y.max(0.0)).left(point.x.max(0.0)))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into(),
            );
        }
        if let Some(category) = self.drawings.open_category_menu {
            layers.push(
                mouse_area(
                    container(space::horizontal())
                        .width(Length::Fill)
                        .height(Length::Fill),
                )
                .on_press(Message::Drawing(DrawingMessage::CloseCategoryMenu))
                .into(),
            );
            layers.push(self.category_menu(category));
        }
        if layers.is_empty() {
            return container(space::horizontal())
                .width(Length::Fill)
                .height(Length::Fill)
                .into();
        }
        iced::widget::stack(layers).into()
    }

    fn category_menu(&self, category: DrawingToolCategory) -> Element<'_, Message> {
        let mut rows =
            column![text(category.label()).size(crate::style::text_size::BODY)].spacing(4);
        for tool in category.tools() {
            let tool = *tool;
            let starred = self.drawings.favorite_tools.contains(&tool);
            let is_selected = self.drawings.active_tool == tool;
            let icon = svg(svg::Handle::from_memory(tool_asset(tool)))
                .width(16)
                .height(16)
                .style(move |theme: &Theme, status| rail_icon_style(theme, status, is_selected));
            let tool_button = button(
                container(
                    row![icon, text(tool.label()).size(crate::style::text_size::BODY)]
                        .spacing(8)
                        .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .align_x(Alignment::Start)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(iced::padding::top(6).bottom(6).left(8).right(8))
            .on_press(Message::Drawing(DrawingMessage::ToolSelected(tool)))
            .style(move |theme, status| category_tool_button_style(theme, status, is_selected));
            let star_icon = crate::style::icons::ui_icon_styled(
                if starred {
                    crate::style::icons::UiIcon::StarFilled
                } else {
                    crate::style::icons::UiIcon::Star
                },
                14,
                move |theme| {
                    let tokens = crate::style::UiTokens::from_theme(theme);
                    if starred {
                        tokens.accent
                    } else {
                        tokens.text_muted
                    }
                },
            );
            let star_button = button(
                container(star_icon)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fixed(24.0))
            .height(Length::Fixed(24.0))
            .padding(0)
            .on_press(Message::Drawing(DrawingMessage::ToggleFavoriteTool(tool)))
            .style(|theme, status| crate::style::button::transparent(theme, status, false));
            let star_button = crate::widget::tooltip_with_delay(
                star_button,
                Some(if starred {
                    "Unpin from toolbar"
                } else {
                    "Pin to toolbar"
                }),
                iced::widget::tooltip::Position::Right,
                crate::widget::DEFAULT_TOOLTIP_DELAY,
            );
            rows = rows.push(
                row![tool_button, star_button]
                    .spacing(4)
                    .align_y(Alignment::Center),
            );
        }

        container(opaque(
            container(rows)
                .style(crate::style::chart_modal)
                .padding(8)
                .width(Length::Fixed(224.0)),
        ))
        .padding(iced::padding::top(category_menu_top_offset(category)).left(6.0))
        .align_x(Alignment::Start)
        .align_y(Alignment::Start)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    pub(super) fn category_recent_tool(&self, category: DrawingToolCategory) -> DrawingTool {
        self.drawings
            .category_recent_tools
            .iter()
            .find(|(candidate, _)| *candidate == category)
            .map(|(_, tool)| *tool)
            .unwrap_or_else(|| category.default_tool())
    }

    pub(in crate::chart::kline) fn drawing_toolbar_rail(&self) -> Element<'_, Message> {
        let active_tool = self.drawings.active_tool;
        let visible = self.drawings.visible;
        let drawing_list_open = self.drawings.drawing_list_open;
        let open_category_menu = self.drawings.open_category_menu;
        let tooltips_suppressed = rail_tooltips_suppressed(open_category_menu);

        let mut items = column![].spacing(3.0).align_x(Alignment::Center);

        items = items
            .push(rail_control_button(
                DrawingRailControlKind::Select,
                tool_asset(DrawingTool::Select),
                tool_tooltip_label(DrawingTool::Select),
                active_tool == DrawingTool::Select,
                false,
                tooltips_suppressed,
            ))
            .push(rule::horizontal(1).style(crate::style::chart_axis_separator));

        for category in DrawingToolCategory::ALL {
            let icon_tool = if active_tool.category() == Some(category) {
                active_tool
            } else {
                self.category_recent_tool(category)
            };
            let emphasized =
                open_category_menu == Some(category) || active_tool.category() == Some(category);
            items = items.push(rail_control_button(
                DrawingRailControlKind::Category(category),
                tool_asset(icon_tool),
                category_tooltip_label(category),
                emphasized,
                open_category_menu == Some(category),
                tooltips_suppressed,
            ));
        }

        if !self.drawings.favorite_tools.is_empty() {
            items = items.push(rule::horizontal(1).style(crate::style::chart_axis_separator));
            for tool in &self.drawings.favorite_tools {
                let tool = *tool;
                items = items.push(rail_control_button(
                    DrawingRailControlKind::PinnedFavorite(tool),
                    tool_asset(tool),
                    tool_tooltip_label(tool),
                    tool == active_tool,
                    false,
                    tooltips_suppressed,
                ));
            }
        }

        items = items.push(rule::horizontal(1).style(crate::style::chart_axis_separator));

        if !self.drawings.drawings.is_empty() {
            items = items.push(rail_control_button(
                DrawingRailControlKind::DrawingsList,
                include_bytes!("../../../../assets/ui/drawing-list.svg"),
                "Drawings list",
                drawing_list_open,
                false,
                tooltips_suppressed,
            ));
        }
        let eye: &'static [u8] = if visible {
            include_bytes!("../../../../assets/ui/drawing-eye.svg")
        } else {
            include_bytes!("../../../../assets/ui/drawing-eye-off.svg")
        };
        items = items
            .push(rail_control_button(
                DrawingRailControlKind::ToggleVisibility,
                eye,
                if visible {
                    "Hide drawings"
                } else {
                    "Show drawings"
                },
                visible,
                false,
                tooltips_suppressed,
            ))
            .push(rail_control_button(
                DrawingRailControlKind::ClearAll,
                include_bytes!("../../../../assets/ui/drawing-trash.svg"),
                "Clear all drawings",
                false,
                false,
                tooltips_suppressed,
            ));

        let scroll = scrollable::Scrollable::with_direction(
            container(items)
                .padding(iced::padding::top(6).bottom(6).left(3).right(5))
                .width(Length::Fill),
            scrollable::Direction::Vertical(
                scrollable::Scrollbar::new()
                    .width(3)
                    .scroller_width(3)
                    .spacing(0),
            ),
        )
        .height(Length::Fill)
        .style(crate::style::scroll_bar);

        container(scroll)
            .width(Length::Fixed(DRAWING_TOOLBAR_WIDTH))
            .height(Length::Fill)
            .style(rail_container_style)
            .into()
    }
}

fn rail_container_style(theme: &Theme) -> container::Style {
    let tokens = crate::style::UiTokens::from_theme(theme);

    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(tokens.panel_bg.into()),
        ..Default::default()
    }
}

fn rail_button_style(theme: &Theme, status: button::Status, is_active: bool) -> button::Style {
    let tokens = crate::style::UiTokens::from_theme(theme);
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);

    let (background, border_color) = if is_active {
        (Some(tokens.accent_subtle), tokens.accent)
    } else if hovered {
        (Some(tokens.hover_surface), Color::TRANSPARENT)
    } else {
        (None, Color::TRANSPARENT)
    };

    button::Style {
        text_color: if is_active {
            tokens.accent
        } else if hovered {
            tokens.text_primary
        } else {
            tokens.text_secondary
        },
        background: background.map(|color| color.into()),
        border: iced::Border {
            radius: crate::style::radius::SM.into(),
            width: 1.0,
            color: border_color,
        },
        ..Default::default()
    }
}

fn rail_icon_style(theme: &Theme, status: svg::Status, is_active: bool) -> svg::Style {
    let tokens = crate::style::UiTokens::from_theme(theme);

    svg::Style {
        color: Some(if is_active {
            tokens.accent
        } else if matches!(status, svg::Status::Hovered) {
            tokens.text_primary
        } else {
            tokens.text_secondary
        }),
    }
}

fn tool_asset(tool: DrawingTool) -> &'static [u8] {
    match tool {
        DrawingTool::Select => include_bytes!("../../../../assets/ui/drawing-select.svg"),
        DrawingTool::Pen => include_bytes!("../../../../assets/ui/drawing-pen.svg"),
        DrawingTool::HorizontalLine => {
            include_bytes!("../../../../assets/ui/drawing-horizontal-line.svg")
        }
        DrawingTool::VerticalLine => {
            include_bytes!("../../../../assets/ui/drawing-vertical-line.svg")
        }
        DrawingTool::Rectangle => include_bytes!("../../../../assets/ui/drawing-rectangle.svg"),
        DrawingTool::Fibonacci => include_bytes!("../../../../assets/ui/drawing-fibonacci.svg"),
        DrawingTool::TrendLine => include_bytes!("../../../../assets/ui/drawing-trend-line.svg"),
        DrawingTool::Text => include_bytes!("../../../../assets/ui/drawing-text.svg"),
        DrawingTool::FixedRangeVolumeProfile => {
            include_bytes!("../../../../assets/ui/drawing-volume-profile.svg")
        }
    }
}

fn rail_icon_button(
    icon: &'static [u8],
    is_active: bool,
    message: Message,
) -> Element<'static, Message> {
    let icon = svg(svg::Handle::from_memory(icon))
        .width(16)
        .height(16)
        .style(move |theme: &Theme, status| rail_icon_style(theme, status, is_active));
    button(
        container(icon)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .width(Length::Fixed(28.0))
    .height(Length::Fixed(28.0))
    .padding(0)
    .on_press(message)
    .style(move |theme, status| rail_button_style(theme, status, is_active))
    .into()
}

fn rail_control_message(kind: DrawingRailControlKind) -> Message {
    match kind {
        DrawingRailControlKind::Select => {
            Message::Drawing(DrawingMessage::ToolSelected(DrawingTool::Select))
        }
        DrawingRailControlKind::Category(category) => {
            Message::Drawing(DrawingMessage::ToggleCategoryMenu(category))
        }
        DrawingRailControlKind::PinnedFavorite(tool) => {
            Message::Drawing(DrawingMessage::ToolSelected(tool))
        }
        DrawingRailControlKind::DrawingsList => Message::Drawing(DrawingMessage::ToggleDrawingList),
        DrawingRailControlKind::ToggleVisibility => {
            Message::Drawing(DrawingMessage::ToggleDrawingsVisibility)
        }
        DrawingRailControlKind::ClearAll => Message::Drawing(DrawingMessage::ClearAllDrawings),
    }
}

pub(super) fn category_chevron_color(
    theme: &Theme,
    is_hovered: bool,
    is_active: bool,
    is_menu_open: bool,
) -> Color {
    let tokens = crate::style::UiTokens::from_theme(theme);
    if is_menu_open || is_active {
        tokens.accent
    } else if is_hovered {
        tokens.text_primary
    } else {
        tokens.text_secondary
    }
}

fn rail_category_button(
    icon: &'static [u8],
    is_active: bool,
    is_menu_open: bool,
    message: Message,
) -> Element<'static, Message> {
    let icon = svg(svg::Handle::from_memory(icon))
        .width(15)
        .height(15)
        .style(move |theme: &Theme, status| rail_icon_style(theme, status, is_active));

    let chevron = crate::style::icons::ui_icon_styled_with_status(
        crate::style::icons::UiIcon::ChevronRight,
        7,
        move |theme, status| {
            category_chevron_color(
                theme,
                matches!(status, svg::Status::Hovered),
                is_active,
                is_menu_open,
            )
        },
    );

    let icon_layer = container(icon)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .padding(iced::padding::right(2.0));
    let chevron_layer = container(chevron)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::End)
        .align_y(Alignment::End)
        .padding(iced::padding::right(1.5).bottom(1.5));

    button(
        container(iced::widget::stack![icon_layer, chevron_layer])
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fixed(28.0))
    .height(Length::Fixed(28.0))
    .padding(0)
    .on_press(message)
    .style(move |theme, status| rail_button_style(theme, status, is_active || is_menu_open))
    .into()
}

fn rail_control_button(
    kind: DrawingRailControlKind,
    icon: &'static [u8],
    label: &'static str,
    is_active: bool,
    is_menu_open: bool,
    suppressed: bool,
) -> Element<'static, Message> {
    let message = rail_control_message(kind);
    let button = if kind.shows_disclosure_arrow() {
        rail_category_button(icon, is_active, is_menu_open, message)
    } else {
        rail_icon_button(icon, is_active, message)
    };

    crate::widget::tooltip_suppressed(
        button,
        Some(label),
        iced::widget::tooltip::Position::Right,
        crate::widget::DEFAULT_TOOLTIP_DELAY,
        suppressed,
    )
}

fn category_tool_button_style(
    theme: &Theme,
    status: button::Status,
    is_selected: bool,
) -> button::Style {
    let tokens = crate::style::UiTokens::from_theme(theme);
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);

    let (background, border_color) = if is_selected {
        (Some(tokens.accent_subtle), tokens.accent)
    } else if hovered {
        (Some(tokens.hover_surface), Color::TRANSPARENT)
    } else {
        (None, Color::TRANSPARENT)
    };

    button::Style {
        text_color: if is_selected {
            tokens.accent
        } else if hovered {
            tokens.text_primary
        } else {
            tokens.text_secondary
        },
        background: background.map(|color| color.into()),
        border: iced::Border {
            radius: crate::style::radius::SM.into(),
            width: 1.0,
            color: border_color,
        },
        ..Default::default()
    }
}

fn category_menu_top_offset(category: DrawingToolCategory) -> f32 {
    let index = DrawingToolCategory::ALL
        .iter()
        .position(|candidate| *candidate == category)
        .unwrap_or(0);
    6.0 + 28.0 + 3.0 + 1.0 + 3.0 + index as f32 * (28.0 + 3.0)
}

fn drawing_list(chart: &KlineChart) -> Element<'_, Message> {
    let header = drag_handle::drag_handle(
        container(
            row![
                svg(svg::Handle::from_memory(include_bytes!(
                    "../../../../assets/ui/drawing-drag-handle.svg"
                )))
                .width(14)
                .height(14),
                text("Drawings list")
                    .size(13)
                    .color(Color::from_rgb(0.68, 0.70, 0.73)),
            ]
            .spacing(5),
        )
        .width(Length::Fill)
        .padding(5),
        |position| Message::Drawing(DrawingMessage::DrawingListDragStarted(position)),
        |position| Message::Drawing(DrawingMessage::DrawingListDragged(position)),
        Message::Drawing(DrawingMessage::DrawingListDragEnded),
    );

    let mut items = column![].spacing(3);
    for drawing in &chart.drawings.drawings {
        let title = drawing_name(&drawing.geometry);
        let position = drawing_position(drawing, chart.tick_size().decimal_places());
        let focus = button(
            text(ellipsize(&format!("{title} - {position}"), 24))
                .size(11)
                .color(Color::from_rgb(0.62, 0.64, 0.67)),
        )
        .padding(4)
        .width(Length::Fill)
        .on_press(Message::Drawing(DrawingMessage::FocusDrawing(drawing.id)))
        .style(|theme, status| crate::style::button::transparent(theme, status, false));
        let action_icon = |bytes: &'static [u8], message| {
            button(
                svg(svg::Handle::from_memory(bytes))
                    .width(14)
                    .height(14)
                    .style(|_: &Theme, _| svg::Style {
                        color: Some(Color::from_rgb(0.58, 0.60, 0.63)),
                    }),
            )
            .width(24)
            .height(24)
            .padding(4)
            .on_press(Message::Drawing(message))
            .style(|theme, status| crate::style::button::transparent(theme, status, false))
        };
        items = items.push(
            container(
                row![
                    focus,
                    action_icon(
                        include_bytes!("../../../../assets/ui/drawing-settings.svg"),
                        DrawingMessage::OpenDrawingSettings(drawing.id),
                    ),
                    action_icon(
                        if drawing.visible {
                            include_bytes!("../../../../assets/ui/drawing-eye.svg")
                        } else {
                            include_bytes!("../../../../assets/ui/drawing-eye-off.svg")
                        },
                        DrawingMessage::ToggleDrawingVisibility(drawing.id),
                    ),
                    container(action_icon(
                        include_bytes!("../../../../assets/ui/drawing-trash.svg"),
                        DrawingMessage::DeleteDrawing(drawing.id),
                    ))
                    .padding(iced::padding::right(10)),
                ]
                .spacing(2),
            )
            .padding(2)
            .style(crate::style::chart_modal),
        );
    }
    container(
        column![
            header,
            scrollable(items).height(Length::Fixed(
                (chart.drawings.drawings.len() as f32 * 30.0).clamp(30.0, 240.0),
            )),
        ]
        .spacing(3),
    )
    .padding(4)
    .width(280)
    .style(crate::style::chart_modal)
    .into()
}

fn drawing_name(geometry: &DrawingGeometry) -> &'static str {
    match geometry {
        DrawingGeometry::Freehand { .. } => "Pen",
        DrawingGeometry::HorizontalLine { .. } => "Horizontal line",
        DrawingGeometry::VerticalLine { .. } => "Vertical line",
        DrawingGeometry::Rectangle { .. } => "Rectangle",
        DrawingGeometry::Fibonacci { .. } => "Fibonacci",
        DrawingGeometry::TrendLine { .. } => "Trend line",
        DrawingGeometry::Text { .. } => "Text",
        DrawingGeometry::FixedRangeVolumeProfile { .. } => "Fixed Range VP",
    }
}

fn drawing_position(drawing: &Drawing, decimals: usize) -> String {
    match &drawing.geometry {
        DrawingGeometry::HorizontalLine { price } => price_label(*price, decimals),
        DrawingGeometry::VerticalLine { x } => x_label(*x),
        DrawingGeometry::Rectangle { first, second }
        | DrawingGeometry::Fibonacci { first, second }
        | DrawingGeometry::TrendLine { first, second } => format!(
            "{} @ {} → {} @ {}",
            x_label(first.x),
            price_label(first.price, decimals),
            x_label(second.x),
            price_label(second.price, decimals),
        ),
        DrawingGeometry::Freehand { points } => points
            .first()
            .map(|point| {
                format!(
                    "{} @ {}",
                    x_label(point.x),
                    price_label(point.price, decimals)
                )
            })
            .unwrap_or_else(|| "Empty".to_string()),
        DrawingGeometry::Text { anchor, .. } => {
            format!(
                "{} @ {}",
                x_label(anchor.x),
                price_label(anchor.price, decimals)
            )
        }
        DrawingGeometry::FixedRangeVolumeProfile { first, second } => {
            format!(
                "{} → {}",
                x_label(DrawingX::Time(*first)),
                x_label(DrawingX::Time(*second))
            )
        }
    }
}

fn ellipsize(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        value.to_string()
    } else {
        format!(
            "{}...",
            value
                .chars()
                .take(max_chars.saturating_sub(3))
                .collect::<String>()
        )
    }
}

fn settings(chart: &KlineChart) -> Element<'_, Message> {
    let Some(drawing) = chart
        .drawings
        .drawings
        .iter()
        .find(|drawing| Some(drawing.id) == chart.drawings.selected)
    else {
        return column![].into();
    };
    if matches!(
        drawing.geometry,
        DrawingGeometry::FixedRangeVolumeProfile { .. }
    ) {
        return fixed_range_volume_profile_settings(drawing);
    }
    let style = &drawing.style;
    let selected_color = Color {
        r: style.color.r,
        g: style.color.g,
        b: style.color.b,
        a: style.color.a,
    };
    let mut controls = column![
        row![
            text("Drawing settings").size(14),
            button(text("×")).on_press(Message::Drawing(DrawingMessage::CloseSettings))
        ]
        .spacing(12),
        text("Color"),
        color_picker(data::config::theme::to_hsva(selected_color), |hsva| {
            let color = data::config::theme::from_hsva(hsva);
            Message::Drawing(DrawingMessage::SetColor(DrawingColor {
                r: color.r,
                g: color.g,
                b: color.b,
                a: color.a,
            }))
        }),
        text("Stroke"),
        slider(1.0..=8.0, style.stroke_width, |v| Message::Drawing(
            DrawingMessage::SetStrokeWidth(v)
        )),
        text(format!("Opacity: {:.0}%", style.opacity * 100.0)),
        slider(0.0..=100.0, style.opacity * 100.0, |v| Message::Drawing(
            DrawingMessage::SetOpacity(v / 100.0)
        )),
    ]
    .spacing(6);

    match &drawing.geometry {
        DrawingGeometry::HorizontalLine { .. } => {
            let input = chart
                .drawings
                .horizontal_line_price_input
                .as_deref()
                .unwrap_or_default();
            controls = controls.push(text("Price")).push(
                text_input("e.g. 63,000", input)
                    .on_input(|value| {
                        Message::Drawing(DrawingMessage::HorizontalLinePriceChanged(value))
                    })
                    .on_submit(Message::Drawing(DrawingMessage::CommitHorizontalLinePrice)),
            );
            controls = controls.push(
                button(text("Apply price"))
                    .on_press(Message::Drawing(DrawingMessage::CommitHorizontalLinePrice)),
            );
        }
        DrawingGeometry::Rectangle { .. } => {
            controls = controls
                .push(text(format!(
                    "Fill opacity: {:.0}%",
                    style.fill_opacity * 100.0
                )))
                .push(slider(0.0..=100.0, style.fill_opacity * 100.0, |v| {
                    Message::Drawing(DrawingMessage::SetFillOpacity(v / 100.0))
                }));
        }
        DrawingGeometry::Text { .. } => {}
        DrawingGeometry::Fibonacci { .. } => {
            controls = controls.push(
                button(text(if style.show_labels {
                    "Hide Fibonacci labels"
                } else {
                    "Show Fibonacci labels"
                }))
                .on_press(Message::Drawing(DrawingMessage::ToggleLabels(
                    !style.show_labels,
                ))),
            );
            controls = controls.push(text("Levels"));
            for (index, level) in style.fibonacci_levels.iter().enumerate() {
                controls = controls.push(
                    button(text(format!(
                        "{} {:.3}",
                        if level.visible { "✓" } else { "○" },
                        level.value
                    )))
                    .on_press(Message::Drawing(
                        DrawingMessage::ToggleFibonacciLevel(index),
                    )),
                );
            }
        }
        _ => {}
    }

    controls = controls.push(
        button(text("Delete drawing")).on_press(Message::Drawing(DrawingMessage::DeleteSelected)),
    );

    container(controls)
        .padding(10)
        .width(iced::Length::Fit.max(240))
        .style(crate::style::chart_modal)
        .into()
}

fn fixed_range_volume_profile_settings(drawing: &Drawing) -> Element<'_, Message> {
    let config = sanitize_volume_profile_config(drawing.style.fixed_range_volume_profile);
    let update = |config| Message::Drawing(DrawingMessage::SetFixedRangeVolumeProfile(config));
    let placement = pick_list(
        SessionProfilePlacement::ALL,
        Some(config.placement),
        move |placement| {
            update(FixedRangeVolumeProfileConfig {
                placement,
                ..config
            })
        },
    );
    let mode = pick_list(SessionProfileMode::ALL, Some(config.mode), move |mode| {
        Message::Drawing(DrawingMessage::SetFixedRangeVolumeProfile(
            FixedRangeVolumeProfileConfig { mode, ..config },
        ))
    });
    let width = slider(10.0..=90.0, config.width_percent, move |width_percent| {
        Message::Drawing(DrawingMessage::SetFixedRangeVolumeProfile(
            FixedRangeVolumeProfileConfig {
                width_percent,
                ..config
            },
        ))
    });
    let value_area = slider(
        50.0..=95.0,
        config.value_area_percent,
        move |value_area_percent| {
            Message::Drawing(DrawingMessage::SetFixedRangeVolumeProfile(
                FixedRangeVolumeProfileConfig {
                    value_area_percent,
                    ..config
                },
            ))
        },
    );
    let rows = slider(1.0..=50.0, config.row_size_ticks as f32, move |value| {
        Message::Drawing(DrawingMessage::SetFixedRangeVolumeProfile(
            FixedRangeVolumeProfileConfig {
                row_size_ticks: value as u16,
                ..config
            },
        ))
    });
    let toggle =
        |label,
         enabled,
         apply: fn(FixedRangeVolumeProfileConfig, bool) -> FixedRangeVolumeProfileConfig| {
            checkbox(enabled).label(label).on_toggle(move |value| {
                Message::Drawing(DrawingMessage::SetFixedRangeVolumeProfile(apply(
                    config, value,
                )))
            })
        };
    let poc = toggle("POC", config.show_poc, |mut value, enabled| {
        value.show_poc = enabled;
        value
    });
    let va = toggle("VAH / VAL", config.show_value_area, |mut value, enabled| {
        value.show_value_area = enabled;
        value
    });
    let vwap = toggle("Range VWAP", config.show_vwap, |mut value, enabled| {
        value.show_vwap = enabled;
        value
    });
    let high_low = toggle(
        "Range high / low",
        config.show_range_high_low,
        |mut value, enabled| {
            value.show_range_high_low = enabled;
            value
        },
    );

    container(
        column![
            row![
                text("Fixed Range Volume Profile").size(14),
                button(text("×")).on_press(Message::Drawing(DrawingMessage::CloseSettings))
            ]
            .spacing(12),
            text("Placement"),
            placement,
            text("Mode"),
            mode,
            text(format!("Width: {:.0}%", config.width_percent)),
            width,
            text(format!("Value area: {:.0}%", config.value_area_percent)),
            value_area,
            text(format!("Ticks / row: {}", config.row_size_ticks)),
            rows,
            row![poc, va].spacing(8),
            vwap,
            high_low,
            button(text("Delete drawing"))
                .on_press(Message::Drawing(DrawingMessage::DeleteSelected)),
        ]
        .spacing(6),
    )
    .padding(10)
    .width(iced::Length::Fit.max(240))
    .style(crate::style::chart_modal)
    .into()
}
