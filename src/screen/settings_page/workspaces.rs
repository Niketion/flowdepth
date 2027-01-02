use crate::{
    Message as AppMessage,
    layout::presets::WorkspacePreset,
    modal,
    modal::pane::mini_tickers_list::MiniPanel,
    screen::dashboard::tickers_table::TickersTable,
    style::{self, UiTokens, text_size},
    widget::{
        column_drag,
        mascot::{self, NeriState},
        workspace_preview::{self, PreviewNode},
    },
};
use data::layout::WorkspaceTemplateId;
use exchange::TickerInfo;
use iced::{
    Alignment, Element, Length, Theme, padding,
    widget::{button, column, container, row, rule, text, text_input, toggler},
};

use super::{
    ActionButtonTone, Message, SettingsPageContext, SettingsPageState, WorkspacesTab,
    action_button, badge, divider_rule, item_card, primary_button, section_card, setting_row,
    standard_button, value_text,
};

const TEMPLATE_GALLERY_GAP: f32 = 10.0;
const TEMPLATE_GALLERY_CARD_PADDING: f32 = 12.0;
const TEMPLATE_GALLERY_PREVIEW_HEIGHT: f32 = 104.0;
const TEMPLATE_GALLERY_MIN_THREE_COLUMNS_WIDTH: f32 = 660.0;
const TEMPLATE_MARKET_PICKER_HEIGHT: f32 = 380.0;
const WORKSPACE_TAB_HEIGHT: f32 = 32.0;
const WORKSPACE_CARD_PREVIEW_WIDTH: f32 = 88.0;
const WORKSPACE_CARD_PREVIEW_HEIGHT: f32 = 56.0;
const WORKSPACE_CARD_DRAG_HANDLE_WIDTH: f32 = 14.0;
const WORKSPACE_CARD_ACTIONS_INSET: f32 = WORKSPACE_CARD_DRAG_HANDLE_WIDTH + 12.0 + 100.0;
const WORKSPACE_MARKET_PICKER_HEIGHT: f32 = 360.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TemplateCardSpec {
    pub template: WorkspaceTemplateId,
    pub name: &'static str,
    pub description: &'static str,
}

pub const WORKSPACE_TEMPLATE_CATALOG: [TemplateCardSpec; 5] = [
    TemplateCardSpec {
        template: WorkspaceTemplateId::FullWorkspace,
        name: "Full Workspace",
        description: "All eight view types in one starter workspace.",
    },
    TemplateCardSpec {
        template: WorkspaceTemplateId::ScalpingOrderFlow,
        name: "Scalping Flow",
        description: "Candlestick, footprint, heatmap, DOM and tape on one market.",
    },
    TemplateCardSpec {
        template: WorkspaceTemplateId::MarketStructure,
        name: "Market Structure",
        description: "Price structure, liquidity heatmap, comparison and news.",
    },
    TemplateCardSpec {
        template: WorkspaceTemplateId::OptionsIntelligence,
        name: "Options Intelligence",
        description: "GEX overlay, standalone GEX chart, DOM and news.",
    },
    TemplateCardSpec {
        template: WorkspaceTemplateId::Blank,
        name: "Blank Workspace",
        description: "Empty single-pane workspace ready to customize.",
    },
];

impl TemplateCardSpec {
    pub fn preview_node(self) -> PreviewNode {
        match WorkspacePreset::from_template_id(self.template) {
            Some(preset) => PreviewNode::from_preset(preset),
            None => PreviewNode::blank(),
        }
    }

    pub fn pane_count(self) -> usize {
        self.preview_node().pane_count()
    }

    pub fn pane_label(self) -> String {
        let count = self.pane_count();
        format!("{count} {}", if count == 1 { "panel" } else { "panels" })
    }
}

pub fn template_spec(template: WorkspaceTemplateId) -> Option<TemplateCardSpec> {
    WORKSPACE_TEMPLATE_CATALOG
        .into_iter()
        .find(|spec| spec.template == template)
}

pub fn template_short_name(template: WorkspaceTemplateId) -> &'static str {
    template_spec(template).map_or("Workspace", |spec| spec.name)
}

pub fn suggested_template_name(
    template: WorkspaceTemplateId,
    market: Option<TickerInfo>,
) -> String {
    crate::modal::layout_manager::suggested_template_name(template_short_name(template), market)
}

pub fn template_gallery_columns(available_width: f32) -> usize {
    if available_width >= TEMPLATE_GALLERY_MIN_THREE_COLUMNS_WIDTH {
        3
    } else {
        2
    }
}

#[derive(Debug, Clone, Default)]
pub struct TemplateGalleryState {
    pub selected_template: Option<WorkspaceTemplateId>,
    pub name: String,
    pub name_edited: bool,
    pub market: Option<TickerInfo>,
    pub market_picker_open: bool,
    pub market_panel: MiniPanel,
}

impl TemplateGalleryState {
    pub fn selected_spec(&self) -> Option<TemplateCardSpec> {
        self.selected_template.and_then(template_spec)
    }

    pub fn effective_market(&self, active_market: Option<TickerInfo>) -> TickerInfo {
        self.market
            .or(active_market)
            .unwrap_or_else(crate::layout::presets::default_ticker)
    }

    pub fn refresh_name(&mut self, active_market: Option<TickerInfo>) {
        if self.name_edited {
            return;
        }
        if let Some(template) = self.selected_template {
            self.name =
                suggested_template_name(template, Some(self.effective_market(active_market)));
        }
    }
}

pub(super) fn workspaces_sections<'a>(
    ctx: &SettingsPageContext<'a>,
    content_width: f32,
) -> Vec<Element<'a, AppMessage>> {
    let mut sections = Vec::new();
    if let Some(feedback) = &ctx.state.workspace_feedback {
        let phase = ctx
            .motion
            .mascot_phase(NeriState::Celebrate, true, true, feedback.started_at);
        sections.push(
            container(
                row![
                    mascot::neri_animated::<AppMessage>(NeriState::Celebrate, 48.0, phase),
                    column![
                        text("Workspace ready")
                            .size(text_size::BODY)
                            .font(style::UI_FONT_SEMIBOLD)
                            .style(style::title_text),
                        text(&feedback.message)
                            .size(text_size::SMALL)
                            .style(style::secondary_text),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                ]
                .spacing(style::spacing::SM)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .padding([style::spacing::SM, style::spacing::MD])
            .style(|theme: &Theme| {
                let tokens = UiTokens::from_theme(theme);
                container::Style {
                    text_color: Some(tokens.text_primary),
                    background: Some(tokens.positive_subtle.into()),
                    border: iced::Border {
                        radius: style::radius::MD.into(),
                        width: 1.0,
                        color: tokens.positive.scale_alpha(0.55),
                    },
                    ..Default::default()
                }
            })
            .into(),
        );
    }
    sections.push(workspaces_tab_bar(ctx.state.workspaces_tab));
    match ctx.state.workspaces_tab {
        WorkspacesTab::Saved => sections.extend(saved_workspaces_sections(ctx)),
        WorkspacesTab::Templates => sections.extend(template_gallery_sections(ctx, content_width)),
    }
    sections
}

fn workspaces_tab_bar<'a>(active: WorkspacesTab) -> Element<'a, AppMessage> {
    let mut tabs = row![].spacing(4).width(Length::Fill);
    for tab in WorkspacesTab::ALL {
        let is_active = tab == active;
        tabs = tabs.push(
            button(
                container(
                    text(tab.label())
                        .size(text_size::BODY)
                        .font(if is_active {
                            style::UI_FONT_SEMIBOLD
                        } else {
                            style::UI_FONT_MEDIUM
                        })
                        .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .height(Length::Fixed(WORKSPACE_TAB_HEIGHT))
            .padding(0)
            .style(move |theme, status| style::controls::nav_item_button(theme, status, is_active))
            .on_press(AppMessage::SettingsPage(Message::SelectWorkspacesTab(tab))),
        );
    }
    container(tabs)
        .width(Length::Fill)
        .padding(3.0)
        .style(|theme: &Theme| {
            let tokens = UiTokens::from_theme(theme);
            container::Style {
                text_color: Some(tokens.text_primary),
                background: Some(tokens.input_bg.into()),
                border: iced::Border {
                    radius: style::radius::MD.into(),
                    width: 1.0,
                    color: tokens.border_default,
                },
                ..Default::default()
            }
        })
        .into()
}

fn workspace_card_style(theme: &Theme, is_active: bool) -> container::Style {
    let tokens = UiTokens::from_theme(theme);
    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(
            if is_active {
                tokens.accent_subtle
            } else {
                tokens.input_bg
            }
            .into(),
        ),
        border: iced::Border {
            radius: style::radius::MD.into(),
            width: 1.0,
            color: if is_active {
                tokens.accent.scale_alpha(0.7)
            } else {
                tokens.border_default
            },
        },
        ..container::Style::default()
    }
}

fn saved_workspaces_sections<'a>(ctx: &SettingsPageContext<'a>) -> Vec<Element<'a, AppMessage>> {
    let active_id = ctx
        .layout_manager
        .active_layout_id()
        .map(|layout| layout.unique);
    let count = ctx.layout_count;
    let saved_label = format!(
        "{count} saved {}",
        if count == 1 {
            "workspace"
        } else {
            "workspaces"
        }
    );
    let top_bar: Element<'a, AppMessage> = container(
        row![
            text(saved_label)
                .size(text_size::SMALL)
                .style(style::secondary_text),
            iced::widget::space::horizontal(),
            standard_button(
                "New blank workspace",
                Some(style::icons::UiIcon::Plus),
                Some(AppMessage::Layouts(
                    modal::layout_manager::Message::AddLayout
                )),
            ),
            standard_button(
                "Create from template",
                Some(style::icons::UiIcon::Layers),
                Some(AppMessage::SettingsPage(Message::SelectWorkspacesTab(
                    WorkspacesTab::Templates
                ))),
            ),
            standard_button(
                "Import workspace",
                Some(style::icons::UiIcon::Folder),
                Some(AppMessage::Layouts(
                    modal::layout_manager::Message::ImportLayout,
                )),
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .into();

    let can_delete = ctx.layout_manager.layouts.len() > 1;
    let mut rows: Vec<Element<'a, AppMessage>> =
        Vec::with_capacity(ctx.layout_manager.layouts.len());
    for layout in &ctx.layout_manager.layouts {
        let id = layout.id.unique;
        let is_active = active_id == Some(id);
        let preview = workspace_preview::view(
            layout.dashboard.layout_preview(),
            WORKSPACE_CARD_PREVIEW_WIDTH,
            WORKSPACE_CARD_PREVIEW_HEIGHT,
            is_active,
        );
        let rename_draft = ctx
            .layout_manager
            .renaming_layout()
            .filter(|(rename_id, _)| *rename_id == id)
            .map(|(_, draft)| draft);
        let picker_panel = ctx
            .layout_manager
            .market_picker_state()
            .filter(|(source, _)| *source == id)
            .map(|(_, panel)| panel);

        let drag_handle = container(style::icons::ui_icon_styled(
            style::icons::UiIcon::MoreHorizontal,
            14,
            |theme| UiTokens::from_theme(theme).text_muted,
        ))
        .width(Length::Fixed(WORKSPACE_CARD_DRAG_HANDLE_WIDTH))
        .height(Length::Fixed(WORKSPACE_CARD_PREVIEW_HEIGHT))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);

        let info: Element<'a, AppMessage> = if let Some(draft) = rename_draft {
            row![
                text_input("Workspace name", draft)
                    .on_input(|value| AppMessage::Layouts(
                        modal::layout_manager::Message::RenameChanged(value),
                    ))
                    .on_submit(AppMessage::Layouts(
                        modal::layout_manager::Message::RenameSubmit,
                    ))
                    .padding(padding::top(6.0).bottom(6.0).left(10.0).right(10.0))
                    .size(text_size::BODY)
                    .style(style::controls::text_input)
                    .width(Length::Fill),
                standard_button(
                    "Save",
                    None,
                    Some(AppMessage::Layouts(
                        modal::layout_manager::Message::RenameSubmit,
                    )),
                ),
                standard_button(
                    "Cancel",
                    None,
                    Some(AppMessage::Layouts(
                        modal::layout_manager::Message::RenameCancel,
                    )),
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .into()
        } else {
            column![
                text(layout.id.name.clone())
                    .size(text_size::BODY)
                    .font(style::UI_FONT_SEMIBOLD)
                    .style(style::title_text)
                    .wrapping(iced::widget::text::Wrapping::None),
                text(modal::layout_manager::workspace_subtitle(layout))
                    .size(text_size::SMALL)
                    .style(style::secondary_text)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(2)
            .width(Length::Fill)
            .into()
        };

        let switch_control: Element<'a, AppMessage> = if is_active {
            badge("Active", style::controls::BadgeTone::Accent)
        } else {
            standard_button(
                "Switch",
                None,
                Some(AppMessage::Layouts(
                    modal::layout_manager::Message::SelectActive(id),
                )),
            )
        };

        let header = row![drag_handle, preview, info, switch_control]
            .spacing(12)
            .align_y(Alignment::Center)
            .width(Length::Fill);
        let mut card = column![header].spacing(10).width(Length::Fill);

        if rename_draft.is_none() {
            let mut actions = row![].spacing(6).align_y(Alignment::Center);
            actions = actions.push(standard_button(
                "Rename",
                Some(style::icons::UiIcon::Edit),
                Some(AppMessage::Layouts(
                    modal::layout_manager::Message::StartRename(id),
                )),
            ));
            actions = actions.push(standard_button(
                "Duplicate",
                Some(style::icons::UiIcon::Copy),
                Some(AppMessage::Layouts(
                    modal::layout_manager::Message::CloneLayout(id),
                )),
            ));
            actions = actions.push(standard_button(
                "Duplicate with market",
                Some(style::icons::UiIcon::Globe),
                Some(AppMessage::Layouts(
                    modal::layout_manager::Message::ToggleMarketPicker(id),
                )),
            ));
            if layout.template_source.is_some() {
                let reset_dialog = crate::screen::ConfirmDialog::new(
                    format!(
                        "Reset \"{}\" to its template? This replaces its panes with a fresh build of the template. Workspace name and market stay the same.",
                        layout.id.name
                    ),
                    Box::new(AppMessage::Layouts(
                        modal::layout_manager::Message::ResetToTemplate(id),
                    )),
                )
                .with_confirm_btn_text("Reset to template".to_string());
                actions = actions.push(standard_button(
                    "Reset to template",
                    Some(style::icons::UiIcon::Refresh),
                    Some(AppMessage::ToggleDialogModal(Some(reset_dialog))),
                ));
            }
            actions = actions.push(standard_button(
                "Export",
                Some(style::icons::UiIcon::Download),
                Some(AppMessage::Layouts(
                    modal::layout_manager::Message::ExportLayout(id),
                )),
            ));
            let delete_message = can_delete.then_some(AppMessage::Layouts(
                modal::layout_manager::Message::RemoveLayout(id),
            ));
            actions = actions.push(action_button(
                "Delete",
                Some(style::icons::UiIcon::Trash),
                ActionButtonTone::Danger,
                delete_message,
            ));
            card = card.push(
                container(actions)
                    .width(Length::Fill)
                    .padding(padding::left(WORKSPACE_CARD_ACTIONS_INSET)),
            );

            if let Some(panel) = picker_panel {
                let picker = panel.view(ctx.tickers_table, None, None).map(|message| {
                    AppMessage::Layouts(modal::layout_manager::Message::MarketPicker(message))
                });
                card = card.push(
                    container(
                        column![
                            text(format!(
                                "Choose a market for a copy of \"{}\".",
                                layout.id.name
                            ))
                            .size(text_size::SMALL)
                            .style(style::secondary_text),
                            container(picker)
                                .width(Length::Fill)
                                .height(Length::Fixed(WORKSPACE_MARKET_PICKER_HEIGHT))
                                .clip(true),
                        ]
                        .spacing(6)
                        .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding(padding::left(WORKSPACE_CARD_ACTIONS_INSET)),
                );
            }
        }

        rows.push(
            container(card)
                .width(Length::Fill)
                .padding(padding::top(10.0).bottom(10.0).right(12.0))
                .style(move |theme: &Theme| workspace_card_style(theme, is_active))
                .into(),
        );
    }

    let workspace_list: Element<'a, AppMessage> = column_drag::Column::with_children(rows)
        .width(Length::Fill)
        .on_drag(|event| AppMessage::Layouts(modal::layout_manager::Message::Reorder(event)))
        .spacing(10)
        .into();

    let auto_save_toggle: Element<'a, AppMessage> = toggler(ctx.auto_save_workspaces)
        .on_toggle(AppMessage::SetAutoSaveWorkspaces)
        .style(style::controls::toggler)
        .into();
    let restore_toggle: Element<'a, AppMessage> = toggler(ctx.restore_last_workspace)
        .on_toggle(AppMessage::SetRestoreLastWorkspace)
        .style(style::controls::toggler)
        .into();

    vec![
        section_card(
            "Saved Workspaces",
            "Drag cards to reorder. Switch, rename, duplicate, reset, export, or remove workspaces. Opening Workspaces keeps the active workspace loaded.",
            vec![top_bar, workspace_list],
        ),
        section_card(
            "Workspace Preferences",
            "Control how workspace changes and startup selection are handled.",
            vec![
                setting_row(
                    "Auto-save workspaces",
                    "Save workspace changes, reorders, renames, deletions, and market switches automatically.",
                    auto_save_toggle,
                ),
                setting_row(
                    "Restore last active workspace on startup",
                    "Reopen the workspace that was active at exit. When off, FlowDepth starts with the first workspace.",
                    restore_toggle,
                ),
                setting_row(
                    "Switch workspaces",
                    "Press Ctrl+1 through Ctrl+9 to jump directly to a saved workspace by position.",
                    value_text("Ctrl+1–9"),
                ),
            ],
        ),
    ]
}

fn template_gallery_sections<'a>(
    ctx: &SettingsPageContext<'a>,
    content_width: f32,
) -> Vec<Element<'a, AppMessage>> {
    let content = column![
        template_gallery(ctx, content_width),
        template_creation_area(ctx)
    ]
    .spacing(14)
    .width(Length::Fill)
    .into();
    vec![section_card(
        "Workspace Templates",
        "Start from a template with its own preview. Creating a workspace never overwrites existing workspaces.",
        vec![content],
    )]
}

fn template_gallery<'a>(
    ctx: &SettingsPageContext<'a>,
    content_width: f32,
) -> Element<'a, AppMessage> {
    let columns = template_gallery_columns(content_width).max(1);
    let gap = TEMPLATE_GALLERY_GAP;
    let preview_width = ((content_width - gap * (columns as f32 - 1.0)) / columns as f32
        - TEMPLATE_GALLERY_CARD_PADDING * 2.0)
        .max(64.0);
    let selected_template = ctx.state.template_gallery.selected_template;
    let mut grid = column![].spacing(gap).width(Length::Fill);

    for row_specs in WORKSPACE_TEMPLATE_CATALOG.chunks(columns) {
        let mut grid_row = row![]
            .spacing(gap)
            .width(Length::Fill)
            .align_y(Alignment::Start);
        for spec in row_specs {
            let is_selected = selected_template == Some(spec.template);
            grid_row = grid_row.push(template_card(*spec, is_selected, preview_width));
        }
        for _ in row_specs.len()..columns {
            grid_row = grid_row.push(iced::widget::Space::new().width(Length::Fill));
        }
        grid = grid.push(grid_row);
    }

    grid.into()
}

fn template_card<'a>(
    spec: TemplateCardSpec,
    is_selected: bool,
    preview_width: f32,
) -> Element<'a, AppMessage> {
    let preview = workspace_preview::view(
        spec.preview_node(),
        preview_width,
        TEMPLATE_GALLERY_PREVIEW_HEIGHT,
        is_selected,
    );
    let badge_tone = if is_selected {
        style::controls::BadgeTone::Accent
    } else {
        style::controls::BadgeTone::Neutral
    };
    let header = row![
        text(spec.name)
            .size(text_size::BODY)
            .font(style::UI_FONT_SEMIBOLD)
            .style(style::title_text)
            .wrapping(iced::widget::text::Wrapping::None),
        iced::widget::space::horizontal(),
        badge(spec.pane_label(), badge_tone),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let content = column![
        preview,
        header,
        text(spec.description)
            .size(text_size::SMALL)
            .style(style::secondary_text)
            .wrapping(iced::widget::text::Wrapping::Word),
    ]
    .spacing(8)
    .width(Length::Fill);

    button(content)
        .width(Length::Fill)
        .padding(TEMPLATE_GALLERY_CARD_PADDING)
        .style(move |theme: &Theme, status| {
            style::controls::template_gallery_card(theme, status, is_selected)
        })
        .on_press(AppMessage::SettingsPage(Message::SelectTemplate(
            spec.template,
        )))
        .into()
}

fn template_creation_area<'a>(ctx: &SettingsPageContext<'a>) -> Element<'a, AppMessage> {
    let Some(spec) = ctx.state.template_gallery.selected_spec() else {
        return container(
            text("Select a template above to configure a new workspace.")
                .size(text_size::SMALL)
                .style(style::secondary_text),
        )
        .width(Length::Fill)
        .padding(12.0)
        .style(item_card)
        .into();
    };
    template_creation_panel(ctx, spec)
}

fn template_creation_panel<'a>(
    ctx: &SettingsPageContext<'a>,
    spec: TemplateCardSpec,
) -> Element<'a, AppMessage> {
    let state: &'a SettingsPageState = ctx.state;
    let gallery = &state.template_gallery;
    let tickers_table: &'a TickersTable = ctx.tickers_table;
    let market = gallery.effective_market(ctx.active_workspace_market);
    let name_value: &'a str = &gallery.name;
    let field_label = |label: &'static str| -> Element<'a, AppMessage> {
        text(label)
            .size(text_size::SMALL)
            .font(style::UI_FONT_MEDIUM)
            .style(style::secondary_text)
            .into()
    };

    let template_row = row![
        text("Template")
            .size(text_size::SMALL)
            .font(style::UI_FONT_MEDIUM)
            .style(style::secondary_text),
        iced::widget::space::horizontal(),
        text(spec.name)
            .size(text_size::BODY)
            .font(style::UI_FONT_SEMIBOLD)
            .style(style::title_text),
        badge(spec.pane_label(), style::controls::BadgeTone::Accent),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let name_input = text_input("Workspace name", name_value)
        .on_input(|value| AppMessage::SettingsPage(Message::TemplateNameChanged(value)))
        .padding(padding::top(6.0).bottom(6.0).left(10.0).right(10.0))
        .style(style::controls::text_input)
        .width(Length::Fill);

    let market_control = row![
        text(format_market_label(market))
            .size(text_size::BODY)
            .font(style::UI_FONT_MEDIUM)
            .style(style::title_text),
        iced::widget::space::horizontal(),
        standard_button(
            if gallery.market_picker_open {
                "Close market picker"
            } else {
                "Change market"
            },
            Some(style::icons::UiIcon::Globe),
            Some(AppMessage::SettingsPage(
                Message::ToggleTemplateMarketPicker
            )),
        ),
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let create_message = AppMessage::Layouts(modal::layout_manager::Message::CreateFromTemplate {
        template: spec.template,
        name: gallery.name.trim().to_string(),
        market: Some(market),
    });

    let mut panel = column![
        template_row,
        rule::horizontal(1.0).style(divider_rule),
        column![field_label("Workspace name"), name_input].spacing(4),
        column![field_label("Primary market"), market_control].spacing(4),
    ]
    .spacing(10)
    .width(Length::Fill);

    if gallery.market_picker_open {
        let picker = gallery
            .market_panel
            .view(tickers_table, None, None)
            .map(|message| AppMessage::SettingsPage(Message::TemplateMarketPicker(message)));
        panel = panel.push(
            container(picker)
                .width(Length::Fill)
                .height(Length::Fixed(TEMPLATE_MARKET_PICKER_HEIGHT))
                .clip(true),
        );
    }

    panel = panel.push(
        row![
            iced::widget::space::horizontal(),
            primary_button(
                "Create workspace",
                Some(style::icons::UiIcon::Plus),
                Some(create_message),
            ),
        ]
        .width(Length::Fill)
        .align_y(Alignment::Center),
    );

    container(panel)
        .width(Length::Fill)
        .padding(14.0)
        .style(item_card)
        .into()
}

fn format_market_label(info: TickerInfo) -> String {
    let (symbol, market_kind) = info.ticker.display_symbol_and_type();
    format!(
        "{symbol} {} · {}",
        crate::screen::shell::format_market_tag(market_kind),
        info.ticker.exchange.venue()
    )
}
