use crate::layout::presets::WorkspacePreset;
use crate::layout::{Layout, LayoutId};
use crate::modal::pane::mini_tickers_list::{self, MiniPanel, RowSelection};
use crate::screen::dashboard::Dashboard;
use crate::screen::dashboard::tickers_table::TickersTable;
use crate::style::{Icon, UiTokens, icon_text};
use crate::widget::column_drag::{self, DragEvent};
use crate::widget::dragger_row;
use crate::widget::workspace_preview::{self, PreviewNode};
use crate::{style, tooltip};

use iced::widget::{
    button, center, column, container, row, scrollable, space, svg, text, text_input,
    tooltip::Position as TooltipPosition,
};
use iced::{Element, Theme, padding, window};
use std::vec;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq)]
pub enum Editing {
    ConfirmingDelete(Uuid),
    Renaming(Uuid, String),
    Preview,
    None,
}

#[derive(Debug, Clone)]
pub enum Message {
    SelectActive(Uuid),
    SetLayoutName(Uuid, String),
    Renaming(String),
    AddLayout,
    CreateFromPreset(WorkspacePreset),
    ToggleAddMenu,
    SaveCurrentAsNew,
    ToggleMarketPicker,
    MarketPicker(mini_tickers_list::Message),
    RequestOverwrite(Uuid),
    ConfirmOverwrite(Uuid),
    CancelOverwrite,
    ExportLayout(Uuid),
    ImportLayout,
    RemoveLayout(Uuid),
    ToggleEditMode(Editing),
    CloneLayout(Uuid),
    Reorder(DragEvent),
}

pub enum Action {
    Select(Uuid),
    Clone(Uuid),
    CloneForMarket {
        source: Uuid,
        ticker: exchange::TickerInfo,
    },
    Overwrite {
        source: Uuid,
        target: Uuid,
    },
    Export(Uuid),
    Import,
    CreateFromPreset(WorkspacePreset),
}

pub struct LayoutManager {
    pub layouts: Vec<Layout>,
    active_layout_id: Option<Uuid>,
    pub edit_mode: Editing,
    add_menu_open: bool,
    overwrite_target: Option<Uuid>,
    market_picker: Option<MiniPanel>,
}

impl LayoutManager {
    pub fn new() -> Self {
        let default_layout = LayoutId {
            unique: Uuid::new_v4(),
            name: "Layout 1".into(),
        };

        Self {
            layouts: vec![Layout {
                id: default_layout.clone(),
                market: None,
                template_source: None,
                dashboard: Dashboard::empty(default_layout.unique),
            }],
            active_layout_id: Some(default_layout.unique),
            edit_mode: Editing::None,
            add_menu_open: false,
            overwrite_target: None,
            market_picker: None,
        }
    }

    pub fn from_config(layouts: Vec<Layout>, active_layout: Option<LayoutId>) -> Self {
        Self {
            layouts,
            active_layout_id: active_layout.map(|l| l.unique),
            edit_mode: Editing::None,
            add_menu_open: false,
            overwrite_target: None,
            market_picker: None,
        }
    }

    pub fn get(&self, unique: Uuid) -> Option<&Layout> {
        self.layouts
            .iter()
            .find(|layout| layout.id.unique == unique)
    }

    pub fn get_mut(&mut self, unique: Uuid) -> Option<&mut Layout> {
        self.layouts
            .iter_mut()
            .find(|layout| layout.id.unique == unique)
    }

    pub fn active_layout_id(&self) -> Option<&LayoutId> {
        self.get(self.active_layout_id?).map(|layout| &layout.id)
    }

    pub fn insert_layout(&mut self, id: LayoutId, dashboard: Dashboard) {
        self.insert_layout_with_context(id, dashboard, None, None);
    }

    pub fn insert_layout_with_context(
        &mut self,
        id: LayoutId,
        dashboard: Dashboard,
        market: Option<exchange::Ticker>,
        template_source: Option<data::layout::WorkspaceTemplateId>,
    ) {
        self.layouts.push(Layout {
            id,
            market,
            template_source,
            dashboard,
        });
    }

    pub fn generate_unique_layout_name(&self) -> String {
        let mut counter = 1;
        loop {
            let candidate = format!("Layout {counter}");
            if !self
                .layouts
                .iter()
                .any(|layout| layout.id.name == candidate)
            {
                return candidate;
            }
            counter += 1;
        }
    }

    pub fn ensure_unique_name(&self, proposed: &str, current_id: Uuid) -> String {
        let base: String = proposed.chars().take(20).collect();
        let mut final_name = base.clone();
        let mut suffix = 2;
        while self
            .layouts
            .iter()
            .any(|layout| layout.id.unique != current_id && layout.id.name == final_name)
        {
            let ending = format!(" ({suffix})");
            let prefix: String = base.chars().take(20 - ending.chars().count()).collect();
            final_name = format!("{prefix}{ending}");
            suffix += 1;
        }
        final_name
    }

    pub fn iter_dashboards_mut(&mut self) -> impl Iterator<Item = &mut Dashboard> {
        self.layouts.iter_mut().map(|entry| &mut entry.dashboard)
    }

    pub fn iter_dashboards(&self) -> impl Iterator<Item = &Dashboard> {
        self.layouts.iter().map(|entry| &entry.dashboard)
    }
    pub fn mut_dashboard(&mut self, id: Uuid) -> Option<&mut Dashboard> {
        self.get_mut(id).map(|e| &mut e.dashboard)
    }

    pub fn park_inactive_layouts(&mut self, active_layout_id: Uuid, main_window: window::Id) {
        self.layouts
            .iter_mut()
            .filter(|layout| layout.id.unique != active_layout_id)
            .for_each(|layout| layout.dashboard.park_for_inactive_layout(main_window));
    }

    pub fn set_active_layout(&mut self, layout_id: Uuid) -> Result<&mut Layout, String> {
        self.active_layout_id = Some(layout_id);

        self.get_mut(layout_id)
            .ok_or_else(|| "Layout not found".into())
    }

    pub fn update(&mut self, message: Message) -> Option<Action> {
        match message {
            Message::SelectActive(id) => {
                self.add_menu_open = false;
                self.overwrite_target = None;
                self.market_picker = None;
                return Some(Action::Select(id));
            }
            Message::ToggleEditMode(new_mode) => {
                self.add_menu_open = false;
                self.overwrite_target = None;
                self.market_picker = None;
                match (&new_mode, &self.edit_mode) {
                    (Editing::Preview, Editing::Preview) => {
                        self.edit_mode = Editing::None;
                    }
                    (Editing::Renaming(id, _), Editing::Renaming(renaming_id, _))
                        if id == renaming_id =>
                    {
                        self.edit_mode = Editing::None;
                    }
                    _ => {
                        self.edit_mode = new_mode;
                    }
                }
            }
            Message::AddLayout => {
                let new_layout = LayoutId {
                    unique: Uuid::new_v4(),
                    name: self.generate_unique_layout_name(),
                };

                self.insert_layout(new_layout.clone(), Dashboard::empty(new_layout.unique));

                self.add_menu_open = false;
                self.overwrite_target = None;

                return Some(Action::Select(new_layout.unique));
            }
            Message::CreateFromPreset(preset) => {
                self.add_menu_open = false;
                self.overwrite_target = None;
                self.market_picker = None;
                self.edit_mode = Editing::None;
                return Some(Action::CreateFromPreset(preset));
            }
            Message::ToggleAddMenu => {
                self.add_menu_open = !self.add_menu_open;
                self.overwrite_target = None;
                self.market_picker = None;
                self.edit_mode = Editing::None;
            }
            Message::ToggleMarketPicker => {
                self.market_picker = if self.market_picker.is_some() {
                    None
                } else {
                    Some(MiniPanel::new())
                };
                self.overwrite_target = None;
            }
            Message::MarketPicker(message) => {
                if let Some(mini_tickers_list::Action::RowSelected(RowSelection::Switch(ticker))) =
                    self.market_picker.as_mut()?.update(message)
                {
                    let source = self.active_layout_id?;
                    self.market_picker = None;
                    self.add_menu_open = false;
                    return Some(Action::CloneForMarket { source, ticker });
                }
            }
            Message::SaveCurrentAsNew => {
                self.add_menu_open = false;
                self.overwrite_target = None;
                if let Some(active) = self.active_layout_id {
                    return Some(Action::Clone(active));
                }
            }
            Message::RequestOverwrite(id) => {
                if Some(id) != self.active_layout_id {
                    self.overwrite_target = Some(id);
                }
            }
            Message::ConfirmOverwrite(target) => {
                let source = self.active_layout_id?;
                if source != target && self.overwrite_target == Some(target) {
                    self.add_menu_open = false;
                    self.overwrite_target = None;
                    return Some(Action::Overwrite { source, target });
                }
            }
            Message::CancelOverwrite => {
                self.overwrite_target = None;
            }
            Message::ExportLayout(id) => {
                self.add_menu_open = false;
                return Some(Action::Export(id));
            }
            Message::ImportLayout => {
                self.add_menu_open = false;
                return Some(Action::Import);
            }
            Message::RemoveLayout(id) => {
                if Some(id) == self.active_layout_id {
                    return None;
                }
                self.layouts.retain(|layout| layout.id.unique != id);
                self.edit_mode = Editing::Preview;
            }
            Message::SetLayoutName(id, new_name) => {
                let unique_name = self.ensure_unique_name(&new_name, id);

                if let Some(layout) = self.get_mut(id) {
                    layout.id.name = unique_name;
                }

                self.edit_mode = Editing::Preview;
            }
            Message::Renaming(name) => {
                self.edit_mode = match self.edit_mode {
                    Editing::Renaming(id, _) => {
                        let truncated = name.chars().take(20).collect();
                        Editing::Renaming(id, truncated)
                    }
                    _ => Editing::None,
                };
            }
            Message::CloneLayout(id) => {
                return Some(Action::Clone(id));
            }
            Message::Reorder(event) => column_drag::reorder_vec(&mut self.layouts, &event),
        }

        None
    }

    pub fn is_selecting_market(&self) -> bool {
        self.add_menu_open && self.market_picker.is_some()
    }

    pub fn view<'a>(&'a self, tickers: &'a TickersTable) -> Element<'a, Message> {
        let mut content = column![].spacing(8);

        let is_edit_mode = self.edit_mode != Editing::None;

        let header_button_padding = padding::top(4).bottom(4).left(8).right(8);

        let edit_btn = if is_edit_mode {
            button(icon_text(style::Icon::Return, 12))
                .on_press(Message::ToggleEditMode(Editing::Preview))
        } else {
            button(text("Edit").size(style::text_size::BODY))
                .on_press(Message::ToggleEditMode(Editing::Preview))
        }
        .padding(header_button_padding)
        .style(move |theme, status| style::controls::ghost_button(theme, status, is_edit_mode));

        content = content.push(row![
            tooltip(
                button(text("+").size(style::text_size::BODY))
                    .padding(header_button_padding)
                    .style(move |theme, status| {
                        style::controls::icon_button(theme, status, self.add_menu_open)
                    })
                    .on_press(Message::ToggleAddMenu),
                Some("Save or create template"),
                TooltipPosition::Top,
            ),
            space::horizontal(),
            if is_edit_mode {
                row![edit_btn]
            } else {
                row![
                    tooltip(
                        button(text("i").size(style::text_size::BODY))
                            .padding(header_button_padding)
                            .style(|theme, status| style::controls::icon_button(
                                theme, status, false
                            )),
                        Some("Layouts won't be saved if app exits abruptly"),
                        TooltipPosition::Top,
                    ),
                    edit_btn,
                ]
                .spacing(4)
            }
        ]);

        if self.add_menu_open
            && let Some(picker) = &self.market_picker
        {
            content = content.push(
                container(
                    column![
                        text("New layout for another market")
                            .size(crate::style::text_size::SECTION),
                        text("Choose a market to copy the current dashboard. GEX panes stay unsupported when the market has no options source.")
                            .size(crate::style::text_size::SMALL),
                        container(picker.view(tickers, None, None).map(Message::MarketPicker))
                            .height(260),
                        button("Back")
                            .style(style::controls::standard_button)
                            .on_press(Message::ToggleMarketPicker),
                    ]
                    .spacing(8),
                )
                .padding(8)
                .style(style::controls::section_card),
            );
        } else if self.add_menu_open {
            let active = self.active_layout_id;
            let mut save_targets = column![].spacing(4);
            for layout in self
                .layouts
                .iter()
                .filter(|layout| Some(layout.id.unique) != active)
            {
                let target = layout.id.unique;
                let target_row: Element<'_, Message> = if self.overwrite_target == Some(target) {
                    row![
                        text(format!("Replace {}?", layout.id.name))
                            .size(crate::style::text_size::BODY),
                        space::horizontal(),
                        button("Cancel")
                            .style(style::controls::standard_button)
                            .on_press(Message::CancelOverwrite),
                        button("Save")
                            .style(style::controls::primary_button)
                            .on_press(Message::ConfirmOverwrite(target)),
                    ]
                    .spacing(6)
                    .align_y(iced::Alignment::Center)
                    .into()
                } else {
                    button(text(layout.id.name.clone()).align_x(iced::Alignment::Start))
                        .width(iced::Length::Fill)
                        .style(|theme, status| style::controls::ghost_button(theme, status, false))
                        .on_press(Message::RequestOverwrite(target))
                        .into()
                };
                save_targets = save_targets.push(target_row);
            }

            let existing = if self.layouts.len() > 1 {
                column![
                    text("Save current to existing").size(crate::style::text_size::SECTION),
                    save_targets,
                ]
                .spacing(6)
            } else {
                column![text("No other templates yet").size(crate::style::text_size::SMALL)]
            };

            let active_actions = if let Some(active) = active {
                column![
                    button(
                        row![icon_text(Icon::Clone, 12), text("Save current as new")].spacing(8)
                    )
                    .style(style::controls::standard_button)
                    .width(iced::Length::Fill)
                    .on_press(Message::SaveCurrentAsNew),
                    button(
                        row![icon_text(Icon::Clone, 12), text("Copy for another market")]
                            .spacing(8)
                    )
                    .style(style::controls::standard_button)
                    .width(iced::Length::Fill)
                    .on_press(Message::ToggleMarketPicker),
                    button(
                        row![
                            template_svg(include_bytes!("../../assets/ui/template-export.svg")),
                            text("Export current"),
                        ]
                        .spacing(8),
                    )
                    .style(style::controls::standard_button)
                    .width(iced::Length::Fill)
                    .on_press(Message::ExportLayout(active)),
                ]
                .spacing(6)
            } else {
                column![]
            };

            let mut preset_buttons = column![].spacing(style::spacing::XS);
            for preset in WorkspacePreset::ALL {
                preset_buttons = preset_buttons.push(preset_button(preset));
            }
            let workspace_presets = column![
                text("Workspace presets").size(crate::style::text_size::SECTION),
                preset_buttons,
            ]
            .spacing(style::spacing::XS);

            content = content.push(
                container(
                    column![
                        workspace_presets,
                        text("Templates").size(crate::style::text_size::SECTION),
                        active_actions,
                        button(row![text("+"), text("Create empty template")].spacing(8))
                            .style(style::controls::standard_button)
                            .width(iced::Length::Fill)
                            .on_press(Message::AddLayout),
                        button(
                            row![
                                template_svg(include_bytes!("../../assets/ui/template-import.svg")),
                                text("Import template"),
                            ]
                            .spacing(8),
                        )
                        .style(style::controls::standard_button)
                        .width(iced::Length::Fill)
                        .on_press(Message::ImportLayout),
                        existing,
                    ]
                    .spacing(8),
                )
                .padding(8)
                .style(style::controls::section_card),
            );
        }

        let mut layout_widgets: Vec<Element<'_, Message>> = vec![];

        for layout in &self.layouts {
            let layout_id = &layout.id;

            let mut layout_row = row![].height(iced::Length::Fixed(32.0)).padding(4);

            let is_active = self.active_layout_id == Some(layout_id.unique);
            match &self.edit_mode {
                Editing::ConfirmingDelete(delete_id) => {
                    if *delete_id == layout_id.unique {
                        let (confirm_btn, cancel_btn) = create_confirm_delete_buttons(layout_id);

                        layout_row = layout_row
                            .push(center(
                                text(format!("Delete {}?", layout.id.name))
                                    .size(crate::style::text_size::BODY),
                            ))
                            .push(confirm_btn)
                            .push(cancel_btn);
                    } else {
                        layout_row = layout_row.push(create_layout_button(layout, None, is_active));
                    }
                }
                Editing::Renaming(renaming_id, name) => {
                    if *renaming_id == layout_id.unique {
                        let input_box = text_input("New layout name", name)
                            .style(style::controls::text_input)
                            .on_input(|new_name| Message::Renaming(new_name.clone()))
                            .on_submit(Message::SetLayoutName(*renaming_id, name.clone()));

                        let (_, cancel_btn) = create_confirm_delete_buttons(layout_id);

                        layout_row = layout_row
                            .push(center(input_box).padding(padding::left(4)))
                            .push(cancel_btn);
                    } else {
                        layout_row = layout_row.push(create_layout_button(layout, None, is_active));
                    }
                }
                Editing::Preview => {
                    layout_row = layout_row
                        .push(create_layout_button(layout, None, is_active))
                        .push(create_clone_button(layout_id))
                        .push(create_rename_button(layout_id));

                    if !is_active {
                        layout_row = layout_row.push(create_delete_button(layout_id));
                    }
                }
                Editing::None => {
                    layout_row = layout_row.push(create_layout_button(
                        layout,
                        if is_active {
                            None
                        } else {
                            Some(Message::SelectActive(layout_id.unique))
                        },
                        is_active,
                    ));
                }
            }

            if is_active && !is_edit_mode {
                layout_row = layout_row
                    .push(container(icon_text(Icon::Checkmark, 12)).padding(padding::right(16)));
            }

            let styled_container = container(layout_row.align_y(iced::Alignment::Center))
                .style(move |theme| {
                    let tokens = UiTokens::from_theme(theme);
                    let color = if is_active {
                        tokens.selection_bg
                    } else {
                        tokens.panel_bg
                    };

                    iced::widget::container::Style {
                        background: Some(color.into()),
                        border: iced::Border {
                            width: 1.0,
                            radius: style::radius::XS.into(),
                            color: if is_active {
                                tokens.accent
                            } else {
                                tokens.border_subtle
                            },
                        },
                        text_color: Some(tokens.text_primary),
                        ..Default::default()
                    }
                })
                .into();

            layout_widgets.push(dragger_row(styled_container, is_edit_mode));
        }

        let layouts_list: Element<'_, Message> = if is_edit_mode {
            column_drag::Column::with_children(layout_widgets)
                .on_drag(Message::Reorder)
                .spacing(4)
                .into()
        } else {
            iced::widget::Column::with_children(layout_widgets)
                .spacing(4)
                .into()
        };

        content = content.push(layouts_list);

        if self.edit_mode == Editing::None {
            let mut presets = column![].spacing(style::spacing::XS);
            for preset in WorkspacePreset::ALL {
                presets = presets.push(compact_preset_button(preset));
            }
            content = content.push(
                column![
                    text("Workspace presets").size(style::text_size::SECTION),
                    presets,
                ]
                .spacing(style::spacing::XS),
            );
        }

        if self.edit_mode != Editing::None {
            content = content.push(
                button(text("Add layout"))
                    .style(style::controls::standard_button)
                    .width(iced::Length::Fill)
                    .on_press(Message::AddLayout),
            );
        };

        scrollable::Scrollable::with_direction(
            content,
            scrollable::Direction::Vertical(
                scrollable::Scrollbar::new().width(8).scroller_width(6),
            ),
        )
        .into()
    }
}

fn compact_preset_button<'a>(preset: WorkspacePreset) -> Element<'a, Message> {
    button(
        row![
            text(preset.short_name()).size(style::text_size::BODY),
            space::horizontal(),
            icon_text(Icon::Clone, 11).style(style::secondary_text),
        ]
        .align_y(iced::Alignment::Center),
    )
    .width(iced::Length::Fill)
    .padding(padding::top(5).bottom(5).left(8).right(8))
    .style(|theme, status| {
        let tokens = UiTokens::from_theme(theme);
        let (background, border, text_color) = match status {
            button::Status::Pressed => (
                tokens.selection_bg,
                tokens.accent_pressed,
                tokens.text_primary,
            ),
            button::Status::Hovered => (tokens.accent_subtle, tokens.accent, tokens.accent),
            button::Status::Disabled => {
                (tokens.input_bg, tokens.border_subtle, tokens.text_disabled)
            }
            button::Status::Active => (tokens.input_bg, tokens.border_default, tokens.text_primary),
        };
        button::Style {
            text_color,
            background: Some(background.into()),
            border: iced::Border {
                width: 1.0,
                radius: style::radius::SM.into(),
                color: border,
            },
            ..Default::default()
        }
    })
    .on_press(Message::CreateFromPreset(preset))
    .into()
}

fn preset_button<'a>(preset: WorkspacePreset) -> button::Button<'a, Message> {
    let preview = PreviewNode::from_preset(preset);
    let pane_count = preview.pane_count();
    button(
        row![
            workspace_preview::view(preview, 72.0, 44.0, false),
            column![
                text(preset.name()).size(crate::style::text_size::BODY),
                text(preset.summary())
                    .size(crate::style::text_size::SMALL)
                    .style(style::muted_text),
                text(format!("{pane_count} panes"))
                    .size(crate::style::text_size::META)
                    .style(style::muted_text),
            ]
            .spacing(style::spacing::XXS)
            .align_x(iced::Alignment::Start),
        ]
        .spacing(style::spacing::SM)
        .align_y(iced::Alignment::Center),
    )
    .width(iced::Length::Fill)
    .style(|theme, status| {
        let tokens = UiTokens::from_theme(theme);
        let (background, border) = match status {
            button::Status::Pressed => (tokens.accent_subtle, tokens.accent_pressed),
            button::Status::Hovered => (tokens.elevated_bg, tokens.accent),
            button::Status::Active => (tokens.panel_bg, tokens.border_subtle),
            button::Status::Disabled => (tokens.input_bg, tokens.border_subtle),
        };
        button::Style {
            text_color: tokens.text_primary,
            background: Some(background.into()),
            border: iced::Border {
                width: 1.0,
                radius: style::radius::MD.into(),
                color: border,
            },
            ..Default::default()
        }
    })
    .on_press(Message::CreateFromPreset(preset))
}

fn create_delete_button<'a>(layout: &LayoutId) -> Element<'a, Message> {
    create_icon_button(
        style::Icon::TrashBin,
        12,
        |theme, status| style::controls::icon_button(theme, *status, false),
        Some(Message::ToggleEditMode(Editing::ConfirmingDelete(
            layout.unique,
        ))),
    )
    .into()
}

fn create_rename_button<'a>(layout: &LayoutId) -> button::Button<'a, Message> {
    create_icon_button(
        style::Icon::Edit,
        12,
        |theme, status| style::controls::icon_button(theme, *status, false),
        Some(Message::ToggleEditMode(Editing::Renaming(
            layout.unique,
            layout.name.clone(),
        ))),
    )
}

fn create_clone_button<'a>(layout: &LayoutId) -> Element<'a, Message> {
    tooltip(
        create_icon_button(
            style::Icon::Clone,
            12,
            |theme, status| style::controls::icon_button(theme, *status, false),
            Some(Message::CloneLayout(layout.unique)),
        ),
        Some("Clone layout"),
        TooltipPosition::Top,
    )
}

fn create_confirm_delete_buttons<'a>(
    layout: &LayoutId,
) -> (button::Button<'a, Message>, button::Button<'a, Message>) {
    let confirm = create_icon_button(
        style::Icon::Checkmark,
        12,
        |theme, status| style::controls::primary_button(theme, *status),
        Some(Message::RemoveLayout(layout.unique)),
    );

    let cancel = create_icon_button(
        style::Icon::Close,
        12,
        |theme, status| style::controls::danger_button(theme, *status),
        Some(Message::ToggleEditMode(Editing::Preview)),
    );

    (confirm, cancel)
}

fn create_layout_button<'a>(
    layout: &Layout,
    on_press: Option<Message>,
    is_active: bool,
) -> Element<'a, Message> {
    let preview = workspace_preview::view(layout.dashboard.layout_preview(), 48.0, 24.0, is_active);
    let mut layout_btn = button(
        row![
            preview,
            text(layout.id.name.clone()).align_y(iced::Alignment::Center),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center),
    )
    .width(iced::Length::Fill)
    .style(move |theme, status| {
        let tokens = UiTokens::from_theme(theme);
        let mut style = style::controls::ghost_button(theme, status, is_active);
        if is_active || status == button::Status::Disabled {
            style.text_color = tokens.text_primary;
        }
        style
    });

    if let Some(msg) = on_press {
        layout_btn = layout_btn.on_press(msg);
    }

    layout_btn.into()
}

fn create_icon_button<'a>(
    icon: style::Icon,
    size: u16,
    style_fn: impl Fn(&Theme, &button::Status) -> button::Style + 'static,
    on_press: Option<Message>,
) -> button::Button<'a, Message> {
    let mut btn = button(icon_text(icon, size).align_y(iced::Alignment::Center))
        .style(move |theme, status| style_fn(theme, &status));

    if let Some(msg) = on_press {
        btn = btn.on_press(msg);
    }

    btn
}

fn template_svg(bytes: &'static [u8]) -> svg::Svg<'static> {
    svg(svg::Handle::from_memory(bytes))
        .width(14)
        .height(14)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(UiTokens::from_theme(theme).text_primary),
        })
}

#[cfg(test)]
mod market_layout_tests {
    use super::*;
    use exchange::{Ticker, TickerInfo, adapter::Exchange};

    #[test]
    fn new_layout_dashboard_uses_layout_id_and_starts_with_one_pane() {
        let manager = LayoutManager::new();
        let layout = &manager.layouts[0];

        assert_eq!(layout.dashboard.layout_id(), layout.id.unique);
        assert_eq!(layout.dashboard.panes.len(), 1);
    }

    #[test]
    fn choosing_market_clones_active_layout_without_mutating_source() {
        let mut manager = LayoutManager::new();
        let source = manager.active_layout_id().unwrap().unique;
        let sol = TickerInfo::new(
            Ticker::new("SOLUSDT", Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        );
        manager.update(Message::ToggleAddMenu);
        manager.update(Message::ToggleMarketPicker);
        assert!(manager.is_selecting_market());
        manager.update(Message::MarketPicker(
            mini_tickers_list::Message::SearchChanged("SOLUSDT".into()),
        ));
        let action = manager.update(Message::MarketPicker(
            mini_tickers_list::Message::RowSelected(RowSelection::Switch(sol)),
        ));
        assert!(
            matches!(action, Some(Action::CloneForMarket { source: id, ticker }) if id == source && ticker == sol)
        );
        assert_eq!(manager.layouts.len(), 1);
        assert_eq!(manager.active_layout_id().unwrap().unique, source);
        assert!(!manager.is_selecting_market());
        assert!(!manager.add_menu_open);
    }

    #[test]
    fn switching_layout_keeps_previous_active_until_application_loads_new_layout() {
        let mut manager = LayoutManager::new();
        let source = manager.active_layout_id().unwrap().unique;
        let new_id = Uuid::new_v4();
        manager.insert_layout(
            LayoutId {
                unique: new_id,
                name: "SOLUSDT".into(),
            },
            Dashboard::empty(new_id),
        );
        assert!(
            matches!(manager.update(Message::SelectActive(new_id)), Some(Action::Select(id)) if id == new_id)
        );
        assert_eq!(manager.active_layout_id().unwrap().unique, source);
        manager.set_active_layout(new_id).unwrap();
        assert_eq!(manager.active_layout_id().unwrap().unique, new_id);
    }

    #[test]
    fn repeated_long_market_names_remain_unique_within_name_limit() {
        let mut manager = LayoutManager::new();
        let symbol = "SOMEMARKETWITHALONGSYMBOLUSDT";
        for _ in 0..3 {
            let id = Uuid::new_v4();
            let name = manager.ensure_unique_name(symbol, id);
            assert!(name.chars().count() <= 20);
            assert!(!manager.layouts.iter().any(|layout| layout.id.name == name));
            manager.insert_layout(LayoutId { unique: id, name }, Dashboard::empty(id));
        }
    }

    #[test]
    fn preset_creation_keeps_existing_layouts_and_generates_unique_names() {
        let mut manager = LayoutManager::new();
        let original = manager.layouts[0].id.clone();
        let mut names = vec![original.name.clone()];
        manager.update(Message::ToggleAddMenu);

        for preset in WorkspacePreset::ALL {
            for _ in 0..2 {
                let action = manager.update(Message::CreateFromPreset(preset));
                let Some(Action::CreateFromPreset(selected)) = action else {
                    panic!("preset must produce a creation action");
                };
                assert_eq!(selected, preset);
                assert!(!manager.add_menu_open);
                let id = Uuid::new_v4();
                let name = manager.ensure_unique_name(preset.short_name(), id);
                assert!(name.chars().count() <= 20);
                assert!(!names.contains(&name));
                manager.insert_layout(
                    LayoutId {
                        unique: id,
                        name: name.clone(),
                    },
                    Dashboard::empty(id),
                );
                names.push(name);
            }
        }

        assert_eq!(manager.layouts.len(), 1 + WorkspacePreset::ALL.len() * 2);
        assert_eq!(manager.layouts[0].id.unique, original.unique);
        assert_eq!(manager.layouts[0].id.name, original.name);
        let mut unique_names = names.clone();
        unique_names.sort();
        unique_names.dedup();
        assert_eq!(unique_names.len(), names.len());
    }
}
