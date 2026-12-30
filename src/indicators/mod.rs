//! Shared indicator browser: catalog-driven discovery, explicit activation and
//! one settings editor. Pane state owns navigation; persisted chart settings
//! remain in data::chart::kline::Config.
mod editors;
mod icons;
mod model;
use crate::{
    screen::dashboard::pane::{self, Message},
    style,
    widget::column_drag,
};
use data::chart::indicator::{
    IndicatorPlacement, UiIndicator,
    catalog::{Group, Icon},
};
use iced::{
    Alignment, Element, Length, Size,
    widget::{
        button, checkbox, column, container, pane_grid, responsive, row, rule, scrollable, space,
        text, text_input, tooltip,
    },
};
pub use model::{Action, State};
use model::{Filter, active, available, has_advanced, matching, meta};

fn message(pane: pane_grid::Pane, action: Action) -> Message {
    Message::PaneEvent(pane, pane::Event::IndicatorMenu(action))
}
fn panel_style(theme: &iced::Theme) -> container::Style {
    let tokens = style::UiTokens::from_theme(theme);
    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(iced::Background::Color(tokens.panel_bg)),
        border: iced::Border {
            width: 1.0,
            radius: style::radius::MD.into(),
            color: tokens.border_subtle,
        },
        ..Default::default()
    }
}

fn header_style(theme: &iced::Theme) -> container::Style {
    let tokens = style::UiTokens::from_theme(theme);
    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(iced::Background::Color(tokens.panel_bg)),
        border: iced::Border {
            width: 1.0,
            radius: style::radius::MD.into(),
            color: tokens.border_default,
        },
        ..Default::default()
    }
}

fn icon_button_style(theme: &iced::Theme, status: button::Status) -> button::Style {
    use iced::widget::button::Status;
    let tokens = style::UiTokens::from_theme(theme);
    let disabled = matches!(status, Status::Disabled);
    let hovered = matches!(status, Status::Hovered | Status::Pressed);
    button::Style {
        text_color: if disabled {
            tokens.text_disabled
        } else {
            tokens.text_primary
        },
        background: Some(iced::Background::Color(if hovered {
            tokens.accent_subtle
        } else {
            tokens.elevated_bg
        })),
        border: iced::Border {
            width: 1.0,
            radius: style::radius::SM.into(),
            color: if hovered {
                tokens.accent
            } else {
                tokens.border_subtle
            },
        },
        ..Default::default()
    }
}

fn tab_style(theme: &iced::Theme, status: button::Status, active: bool) -> button::Style {
    use iced::widget::button::Status;
    let tokens = style::UiTokens::from_theme(theme);
    let disabled = matches!(status, Status::Disabled);
    let hovered = matches!(status, Status::Hovered | Status::Pressed);
    button::Style {
        text_color: if disabled {
            tokens.text_disabled
        } else if active {
            tokens.text_primary
        } else {
            tokens.text_secondary
        },
        background: Some(iced::Background::Color(if active {
            tokens.selection_bg
        } else if hovered {
            tokens.accent_subtle
        } else {
            tokens.elevated_bg
        })),
        border: iced::Border {
            width: 1.0,
            radius: style::radius::SM.into(),
            color: if active {
                tokens.accent
            } else if disabled {
                tokens.border_subtle
            } else if hovered {
                tokens.border_strong
            } else {
                tokens.border_subtle
            },
        },
        ..Default::default()
    }
}

fn row_style(
    theme: &iced::Theme,
    status: button::Status,
    focused: bool,
    enabled: bool,
) -> button::Style {
    use iced::widget::button::Status;
    let tokens = style::UiTokens::from_theme(theme);
    let disabled = matches!(status, Status::Disabled);
    let hovered = matches!(status, Status::Hovered | Status::Pressed);
    button::Style {
        text_color: if disabled {
            tokens.text_disabled
        } else if enabled || focused {
            tokens.text_primary
        } else {
            tokens.text_secondary
        },
        background: Some(iced::Background::Color(if focused {
            tokens.selection_bg
        } else if hovered {
            tokens.accent_subtle
        } else if enabled {
            tokens.elevated_bg
        } else {
            tokens.panel_bg
        })),
        border: iced::Border {
            width: 1.0,
            radius: style::radius::SM.into(),
            color: if focused {
                tokens.accent
            } else if enabled {
                tokens.accent.scale_alpha(0.55)
            } else if hovered {
                tokens.border_strong
            } else {
                tokens.border_subtle
            },
        },
        ..Default::default()
    }
}

fn text_input_style(
    theme: &iced::Theme,
    status: iced::widget::text_input::Status,
) -> iced::widget::text_input::Style {
    use iced::widget::text_input::Status;
    let tokens = style::UiTokens::from_theme(theme);
    let (background, border) = match status {
        Status::Focused { .. } => (tokens.input_bg, tokens.accent),
        Status::Hovered => (tokens.input_bg, tokens.border_strong),
        Status::Disabled => (tokens.panel_bg, tokens.border_subtle),
        Status::Active => (tokens.input_bg, tokens.border_default),
    };
    iced::widget::text_input::Style {
        background: background.into(),
        border: iced::Border {
            width: 1.0,
            radius: style::radius::SM.into(),
            color: border,
        },
        placeholder: tokens.text_muted,
        value: tokens.text_primary,
        selection: tokens.selection_bg,
    }
}

pub fn view<'a>(pane: pane_grid::Pane, state: &'a pane::State) -> Element<'a, Message> {
    container(responsive(move |size| browser(pane, state, size)))
        .width(Length::Fill.max(880))
        .height(Length::Fill.max(620))
        .id(iced::widget::Id::new("indicator-dialog"))
        .padding(style::spacing::LG)
        .style(style::chart_modal)
        .into()
}
fn browser<'a>(pane: pane_grid::Pane, state: &'a pane::State, size: Size) -> Element<'a, Message> {
    let menu = &state.indicator_menu;
    let market = state
        .stream_pair()
        .map_or(exchange::adapter::MarketKind::LinearPerps, |info| {
            info.market_type()
        });
    let available = available(&state.content, market);
    let active = active(&state.content);
    let focused = menu.selection(&available, &active);
    let narrow = size.width < 620.0;
    let close = tooltip(
        button(icons::glyph(icons::CLOSE, 16.0))
            .padding(style::spacing::SM)
            .on_press(Message::PaneEvent(pane, pane::Event::HideModal))
            .style(icon_button_style),
        "Close · Esc",
        tooltip::Position::Bottom,
    );
    let subtitle = state.stream_pair().map_or_else(
        || "Chart studies".to_string(),
        |info| info.ticker.display_symbol_and_type().0,
    );
    let heading = row![
        icons::indicator(Icon::Levels, 20.0).style(|theme: &iced::Theme, _| {
            let tokens = style::UiTokens::from_theme(theme);
            iced::widget::svg::Style {
                color: Some(tokens.accent),
            }
        }),
        column![
            text("Indicators")
                .size(style::text_size::TITLE + 2.0)
                .style(style::title_text),
            text(subtitle)
                .size(style::text_size::SMALL)
                .style(style::muted_text)
        ]
        .spacing(style::spacing::XXS),
        space::horizontal(),
        container(close).id("indicator-close")
    ]
    .spacing(style::spacing::MD)
    .align_y(Alignment::Center);
    let header = container(heading)
        .padding([style::spacing::SM, style::spacing::MD])
        .width(Length::Fill)
        .style(header_style);
    let content: Element<_> = if narrow && menu.compact_detail {
        detail(pane, state, focused, &active, true)
    } else {
        let list = listing(pane, menu, &available, &active, focused);
        if narrow {
            list
        } else {
            row![
                container(list).width(270),
                rule::vertical(1).style(style::split_ruler),
                detail(pane, state, focused, &active, false)
            ]
            .spacing(style::spacing::MD)
            .height(Length::Fill)
            .into()
        }
    };
    column![header, content]
        .spacing(style::spacing::SM)
        .height(Length::Fill)
        .into()
}
fn listing<'a>(
    pane: pane_grid::Pane,
    menu: &'a State,
    available: &[UiIndicator],
    active: &[UiIndicator],
    focused: Option<UiIndicator>,
) -> Element<'a, Message> {
    let search = row![
        icons::glyph(icons::SEARCH, 16.0).style(|theme: &iced::Theme, _| {
            let tokens = style::UiTokens::from_theme(theme);
            iced::widget::svg::Style {
                color: Some(tokens.text_muted),
            }
        }),
        text_input("Search indicators", &menu.query)
            .id(menu.search_id.clone())
            .on_input(move |query| message(pane, Action::Query(query)))
            .padding([style::spacing::XS, style::spacing::SM])
            .style(text_input_style)
    ]
    .spacing(style::spacing::SM)
    .align_y(Alignment::Center);
    let tab = |label: String, filter: Filter| {
        button(
            text(label)
                .size(style::text_size::BODY)
                .wrapping(iced::widget::text::Wrapping::None),
        )
        .width(Length::Fill)
        .padding([style::spacing::SM, style::spacing::MD])
        .on_press(message(pane, Action::Filter(filter)))
        .style(move |theme, status| tab_style(theme, status, menu.filter == filter))
    };
    let tabs = row![
        tab("All indicators".into(), Filter::All),
        tab(format!("On chart ({})", active.len()), Filter::Active)
    ]
    .spacing(style::spacing::XS);
    let matches = matching(available, active, menu);
    let mut groups = column![].spacing(style::spacing::SM);
    if matches.is_empty() {
        groups = groups.push(
            container(
                text(if menu.query.trim().is_empty() {
                    "No indicators on this chart."
                } else {
                    "No matching indicators."
                })
                .size(style::text_size::BODY)
                .style(style::muted_text),
            )
            .padding(style::spacing::SM),
        );
    }
    if menu.filter == Filter::Active {
        let panels: Vec<_> = matches
            .iter()
            .copied()
            .filter(|id| meta(*id).placement != IndicatorPlacement::Overlay)
            .collect();
        let overlays: Vec<_> = matches
            .iter()
            .copied()
            .filter(|id| meta(*id).placement == IndicatorPlacement::Overlay)
            .collect();
        let can_reorder = menu.can_reorder() && panels.len() > 1;
        if !panels.is_empty() {
            groups = groups.push(
                container(
                    text(if can_reorder {
                        "Panels · drag to reorder"
                    } else {
                        "Panels"
                    })
                    .size(style::text_size::SMALL)
                    .style(style::muted_text),
                )
                .padding(iced::padding::top(style::spacing::SM).bottom(style::spacing::XXS)),
            );
            if can_reorder {
                let mut ordered = column_drag::Column::new()
                    .width(Length::Fill)
                    .spacing(style::spacing::XS)
                    .on_drag(move |event| message(pane, Action::ReorderPanels(event)));
                for id in panels {
                    ordered = ordered.push(indicator_row(
                        pane,
                        id,
                        active.contains(&id),
                        focused == Some(id),
                        true,
                    ));
                }
                groups = groups.push(ordered);
            } else {
                for id in panels {
                    groups = groups.push(indicator_row(pane, id, true, focused == Some(id), false));
                }
            }
        }
        if !overlays.is_empty() {
            groups = groups.push(
                container(
                    text("On price chart")
                        .size(style::text_size::SMALL)
                        .style(style::muted_text),
                )
                .padding(iced::padding::top(style::spacing::SM).bottom(style::spacing::XXS)),
            );
            for id in overlays {
                groups = groups.push(indicator_row(pane, id, true, focused == Some(id), false));
            }
        }
    } else {
        for group in Group::ALL {
            let entries: Vec<_> = matches
                .iter()
                .copied()
                .filter(|id| meta(*id).group == group)
                .collect();
            if entries.is_empty() {
                continue;
            }
            groups = groups.push(
                container(
                    text(group.label())
                        .size(style::text_size::SMALL)
                        .style(style::muted_text),
                )
                .padding(iced::padding::top(style::spacing::SM).bottom(style::spacing::XXS)),
            );
            for id in entries {
                groups = groups.push(indicator_row(
                    pane,
                    id,
                    active.contains(&id),
                    focused == Some(id),
                    false,
                ));
            }
        }
    }
    container(
        column![
            search,
            tabs,
            rule::horizontal(1).style(style::split_ruler),
            scrollable(container(groups).padding(iced::padding::right(style::spacing::MD + 2.0)))
                .id(menu.list_scroll_id.clone())
                .height(Length::Fill)
                .style(style::scroll_bar)
        ]
        .spacing(style::spacing::SM)
        .height(Length::Fill),
    )
    .id("indicator-browser-list")
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(style::spacing::SM)
    .style(panel_style)
    .into()
}
fn indicator_row<'a>(
    pane: pane_grid::Pane,
    indicator: UiIndicator,
    enabled: bool,
    focused: bool,
    draggable: bool,
) -> Element<'a, Message> {
    let entry = meta(indicator);
    let icon = icons::indicator(entry.icon, 16.0).style(move |theme: &iced::Theme, _| {
        let tokens = style::UiTokens::from_theme(theme);
        iced::widget::svg::Style {
            color: Some(if enabled {
                tokens.accent
            } else {
                tokens.text_muted
            }),
        }
    });
    let label = text(entry.name)
        .size(style::text_size::BODY)
        .style(move |theme: &iced::Theme| {
            let tokens = style::UiTokens::from_theme(theme);
            iced::widget::text::Style {
                color: Some(if enabled {
                    tokens.text_primary
                } else {
                    tokens.text_secondary
                }),
            }
        });
    let mut content = row![icon, label]
        .spacing(style::spacing::SM)
        .align_y(Alignment::Center);
    if enabled {
        content = content.push(container(space().width(6).height(6)).style(
            |theme: &iced::Theme| {
                let tokens = style::UiTokens::from_theme(theme);
                container::Style {
                    background: Some(iced::Background::Color(tokens.accent)),
                    border: iced::Border {
                        radius: style::radius::SM.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }
            },
        ));
    }
    let select = button(content)
        .on_press(message(pane, Action::Select(indicator)))
        .padding(style::spacing::SM)
        .width(Length::Fill)
        .style(move |theme, status| row_style(theme, status, focused, enabled));
    let enable_toggle = checkbox(enabled)
        .on_toggle(move |enabled| message(pane, Action::Enable { indicator, enabled }));
    let controls = row![
        container(select)
            .id(format!("indicator-select-{}", entry.name))
            .width(Length::Fill),
        container(enable_toggle).id(format!("indicator-enable-{}", entry.name))
    ]
    .spacing(style::spacing::SM)
    .align_y(Alignment::Center);
    if draggable {
        row![
            container(
                icons::glyph(icons::DRAG, 12.0).style(|theme: &iced::Theme, _| {
                    let tokens = style::UiTokens::from_theme(theme);
                    iced::widget::svg::Style {
                        color: Some(tokens.text_muted),
                    }
                })
            )
            .width(14)
            .align_y(Alignment::Center),
            controls
        ]
        .align_y(Alignment::Center)
        .into()
    } else {
        controls.into()
    }
}
fn detail<'a>(
    pane: pane_grid::Pane,
    state: &'a pane::State,
    indicator: Option<UiIndicator>,
    active: &[UiIndicator],
    narrow: bool,
) -> Element<'a, Message> {
    let Some(indicator) = indicator else {
        return container(
            text("Choose an indicator to see its settings.")
                .size(style::text_size::BODY)
                .style(style::muted_text),
        )
        .width(Length::Fill)
        .padding(style::spacing::MD)
        .style(panel_style)
        .into();
    };
    let entry = meta(indicator);
    let placement = if entry.placement == IndicatorPlacement::Overlay {
        "On price chart"
    } else {
        "Separate panel"
    };
    let on_chart = active.contains(&indicator);
    let status = if on_chart { "On chart" } else { "Not on chart" };
    let mut contents = column![].spacing(style::spacing::MD);
    if narrow {
        contents = contents.push(
            button(
                row![
                    icons::glyph(icons::BACK, 14.0).style(|theme: &iced::Theme, _| {
                        let tokens = style::UiTokens::from_theme(theme);
                        iced::widget::svg::Style {
                            color: Some(tokens.text_secondary),
                        }
                    }),
                    text("Back to indicators").size(style::text_size::BODY)
                ]
                .spacing(style::spacing::XS)
                .align_y(Alignment::Center),
            )
            .padding([style::spacing::XS, style::spacing::SM])
            .on_press(message(pane, Action::Back))
            .style(|theme, status| style::button::transparent(theme, status, false)),
        );
    }
    contents = contents
        .push(
            row![
                icons::indicator(entry.icon, 20.0).style(move |theme: &iced::Theme, _| {
                    let tokens = style::UiTokens::from_theme(theme);
                    iced::widget::svg::Style {
                        color: Some(if on_chart {
                            tokens.accent
                        } else {
                            tokens.text_secondary
                        }),
                    }
                }),
                text(entry.name)
                    .size(style::text_size::TITLE + 2.0)
                    .style(style::title_text)
            ]
            .spacing(style::spacing::SM)
            .align_y(Alignment::Center),
        )
        .push(
            text(format!("{status} · {placement}"))
                .size(style::text_size::SMALL)
                .style(style::muted_text),
        )
        .push(
            text(entry.description)
                .size(style::text_size::BODY)
                .style(style::secondary_text),
        );
    if has_advanced(indicator) {
        contents = contents.push(
            checkbox(state.indicator_menu.advanced)
                .label("Advanced settings")
                .on_toggle(move |advanced| message(pane, Action::Advanced(advanced))),
        );
    }
    let editor = match &state.content {
        pane::Content::Kline {
            chart: Some(chart), ..
        } => editors::view(
            entry.editor,
            pane,
            state,
            chart.visual_config(),
            chart.volume_bubble_qty_scale(),
        ),
        pane::Content::Heatmap {
            chart: Some(chart), ..
        } => editors::view_heatmap(
            entry.editor,
            pane,
            chart.visual_config(),
            state.stream_pair().map(|ti| ti.exchange()),
        ),
        pane::Content::ShaderHeatmap {
            chart: Some(chart), ..
        } => editors::view_heatmap(
            entry.editor,
            pane,
            chart.visual_config(),
            state.stream_pair().map(|ti| ti.exchange()),
        ),
        _ => text("This indicator has no additional settings.")
            .size(style::text_size::BODY)
            .style(style::secondary_text)
            .into(),
    };
    contents = contents
        .push(rule::horizontal(1).style(style::split_ruler))
        .push(editor);
    container(
        scrollable(container(contents).padding(iced::padding::right(style::spacing::MD + 2.0)))
            .id(state.indicator_menu.settings_scroll_id.clone())
            .height(Length::Fill)
            .style(style::scroll_bar),
    )
    .id("indicator-browser-detail")
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(style::spacing::MD)
    .style(panel_style)
    .into()
}

/// Render one modal for this window, outside individual pane bounds.
pub fn overlay<'a>(
    base: Element<'a, Message>,
    panes: &'a pane_grid::State<pane::State>,
) -> Element<'a, Message> {
    let Some((id, state)) = panes
        .iter()
        .find(|(_, state)| state.modal == Some(crate::modal::pane::Modal::Indicators))
    else {
        return base;
    };
    let close = Message::PaneEvent(*id, pane::Event::HideModal);
    let dialog = iced::widget::opaque(view(*id, state));
    let layer = iced::widget::mouse_area(
        container(dialog)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(20)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(|_theme| iced::widget::container::Style {
                background: Some(iced::Color::BLACK.scale_alpha(0.5).into()),
                ..Default::default()
            }),
    )
    .on_press(close);
    let base = container(base).width(Length::Fill).height(Length::Fill);
    iced::widget::stack![base, layer].into()
}
pub fn reorder_panels(
    indicators: &mut [data::chart::indicator::KlineIndicator],
    event: &column_drag::DragEvent,
) {
    model::reorder_panels(indicators, event)
}

pub fn supports(state: &pane::State, indicator: UiIndicator) -> bool {
    let market = state
        .stream_pair()
        .map_or(exchange::adapter::MarketKind::LinearPerps, |info| {
            info.market_type()
        });
    available(&state.content, market).contains(&indicator)
}

#[cfg(test)]
mod tests;
