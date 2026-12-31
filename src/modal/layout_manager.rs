use crate::layout::presets::WorkspacePreset;
use crate::layout::{Layout, LayoutId};
use crate::modal::pane::mini_tickers_list::{self, MiniPanel, RowSelection};
use crate::screen::dashboard::Dashboard;
use crate::screen::dashboard::tickers_table::TickersTable;
use crate::style::icons::UiIcon;
use crate::style::{self, UiTokens};
use crate::widget::column_drag::{self, DragEvent};
use crate::widget::workspace_preview;

use iced::widget::{
    button, column, container, responsive, row, rule, scrollable, space, text, text_input,
    tooltip::Position as TooltipPosition,
};
use iced::{Alignment, Border, Color, Element, Length, Shadow, Theme, Vector, padding, window};
use uuid::Uuid;

const DROPDOWN_WIDTH: f32 = 374.0;
const MARKET_PICKER_WIDTH: f32 = 400.0;
const ROW_HEIGHT: f32 = 58.0;
const ROW_CONTENT_HEIGHT: f32 = 56.0;
const PANEL_VERTICAL_PADDING: f32 = 12.0;
const PANEL_FIXED_HEIGHT: f32 = 160.0;
const MAX_LIST_HEIGHT: f32 = 420.0;
const MAX_WORKSPACE_NAME_CHARS: usize = 36;
const MENU_EXTRA_HEIGHT: f32 = 250.0;
const DELETE_EXTRA_HEIGHT: f32 = 98.0;

#[derive(Debug, Clone)]
pub enum Message {
    SelectActive(Uuid),
    SearchChanged(String),
    ClearSearch,
    MoveHighlight(isize),
    ActivateHighlighted,
    AddLayout,
    CreateFromPreset(WorkspacePreset),
    CreateFromTemplate {
        template: data::layout::WorkspaceTemplateId,
        name: String,
        market: Option<exchange::TickerInfo>,
    },
    ToggleRowMenu(Uuid),
    StartRename(Uuid),
    RenameChanged(String),
    RenameSubmit,
    RenameCancel,
    ToggleMarketPicker(Uuid),
    MarketPicker(mini_tickers_list::Message),
    RequestDelete(Uuid),
    CancelDelete,
    ConfirmDelete(Uuid),
    ExportLayout(Uuid),
    ImportLayout,
    RemoveLayout(Uuid),
    ResetToTemplate(Uuid),
    CloneLayout(Uuid),
    Reorder(DragEvent),
    Dismiss,
    BrowseTemplates,
    ManageWorkspaces,
}

pub enum Action {
    Select(Uuid),
    Clone(Uuid),
    CloneForMarket {
        source: Uuid,
        ticker: exchange::TickerInfo,
    },
    Export(Uuid),
    Import,
    CreateFromPreset(WorkspacePreset),
    CreateFromTemplate {
        template: data::layout::WorkspaceTemplateId,
        name: String,
        market: Option<exchange::TickerInfo>,
    },
    Deleted {
        removed: Uuid,
        next_active: Option<Uuid>,
    },
    ResetToTemplate(Uuid),
    Dismiss,
    BrowseTemplates,
    ManageWorkspaces,
}

struct RenameState {
    id: Uuid,
    draft: String,
}

struct MarketPickerState {
    source: Uuid,
    panel: MiniPanel,
}

pub struct LayoutManager {
    pub layouts: Vec<Layout>,
    active_layout_id: Option<Uuid>,
    search_query: String,
    highlighted: usize,
    open_menu: Option<Uuid>,
    rename: Option<RenameState>,
    delete_confirm: Option<Uuid>,
    market_picker: Option<MarketPickerState>,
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
            search_query: String::new(),
            highlighted: 0,
            open_menu: None,
            rename: None,
            delete_confirm: None,
            market_picker: None,
        }
    }

    pub fn from_config(layouts: Vec<Layout>, active_layout: Option<LayoutId>) -> Self {
        Self {
            layouts,
            active_layout_id: active_layout.map(|l| l.unique),
            search_query: String::new(),
            highlighted: 0,
            open_menu: None,
            rename: None,
            delete_confirm: None,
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

    pub fn renaming_layout(&self) -> Option<(Uuid, &str)> {
        self.rename
            .as_ref()
            .map(|rename| (rename.id, rename.draft.as_str()))
    }

    pub fn market_picker_state(&self) -> Option<(Uuid, &MiniPanel)> {
        self.market_picker
            .as_ref()
            .map(|picker| (picker.source, &picker.panel))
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
        let proposed = proposed.trim();
        let base: String = if proposed.is_empty() {
            "Workspace".to_string()
        } else {
            proposed.chars().take(MAX_WORKSPACE_NAME_CHARS).collect()
        };
        let mut final_name = base.clone();
        let mut suffix = 2;
        while self
            .layouts
            .iter()
            .any(|layout| layout.id.unique != current_id && layout.id.name == final_name)
        {
            let ending = format!(" ({suffix})");
            let prefix_len = MAX_WORKSPACE_NAME_CHARS.saturating_sub(ending.chars().count());
            let prefix: String = base.chars().take(prefix_len).collect();
            final_name = format!("{prefix}{ending}");
            suffix += 1;
        }
        final_name
    }

    pub fn suggested_clone_name(
        &self,
        source: Uuid,
        ticker: exchange::Ticker,
        new_id: Uuid,
    ) -> String {
        let base = self
            .get(source)
            .map(|layout| layout.id.name.as_str())
            .unwrap_or("Workspace");
        let proposed = suggested_market_name(base, ticker);
        self.ensure_unique_name(&proposed, new_id)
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

    pub fn is_selecting_market(&self) -> bool {
        self.market_picker.is_some()
    }

    pub fn handle_escape(&mut self) -> bool {
        if self.market_picker.is_some() {
            self.market_picker = None;
            return true;
        }
        if self.rename.is_some() {
            self.rename = None;
            return true;
        }
        if self.delete_confirm.is_some() {
            self.delete_confirm = None;
            return true;
        }
        if self.open_menu.is_some() {
            self.open_menu = None;
            return true;
        }
        false
    }

    pub fn reset_switcher_state(&mut self) {
        self.search_query.clear();
        self.highlighted = 0;
        self.open_menu = None;
        self.rename = None;
        self.delete_confirm = None;
        self.market_picker = None;
    }

    fn reset_transient_state(&mut self) {
        self.open_menu = None;
        self.rename = None;
        self.delete_confirm = None;
        self.market_picker = None;
    }

    fn clamp_highlight(&mut self) {
        let len = self.filtered_indices().len();
        if len == 0 {
            self.highlighted = 0;
        } else {
            self.highlighted = self.highlighted.min(len - 1);
        }
    }

    fn select_layout(&mut self, id: Uuid) -> Option<Action> {
        self.get(id)?;
        let is_active = self.active_layout_id == Some(id);
        self.reset_switcher_state();
        if is_active {
            Some(Action::Dismiss)
        } else {
            Some(Action::Select(id))
        }
    }

    fn remove_layout(&mut self, id: Uuid) -> Option<Action> {
        if self.layouts.len() <= 1 {
            return None;
        }
        let index = self
            .layouts
            .iter()
            .position(|layout| layout.id.unique == id)?;
        let was_active = self.active_layout_id == Some(id);
        self.layouts.remove(index);

        let next_active = if was_active {
            let neighbor_index = if index > 0 {
                index - 1
            } else {
                index.min(self.layouts.len().saturating_sub(1))
            };
            let neighbor = self
                .layouts
                .get(neighbor_index)
                .map(|layout| layout.id.unique);
            if let Some(next) = neighbor {
                self.active_layout_id = Some(next);
            }
            neighbor
        } else {
            None
        };

        if self.open_menu == Some(id) {
            self.open_menu = None;
        }
        if self.rename.as_ref().is_some_and(|rename| rename.id == id) {
            self.rename = None;
        }
        if self.delete_confirm == Some(id) {
            self.delete_confirm = None;
        }
        if self
            .market_picker
            .as_ref()
            .is_some_and(|picker| picker.source == id)
        {
            self.market_picker = None;
        }
        self.clamp_highlight();

        Some(Action::Deleted {
            removed: id,
            next_active,
        })
    }

    fn filtered_indices(&self) -> Vec<usize> {
        let query = self.search_query.trim().to_lowercase();
        if query.is_empty() {
            return (0..self.layouts.len()).collect();
        }
        self.layouts
            .iter()
            .enumerate()
            .filter(|(_, layout)| layout_matches_query(layout, &query))
            .map(|(index, _)| index)
            .collect()
    }

    pub fn update(&mut self, message: Message) -> Option<Action> {
        match message {
            Message::SelectActive(id) => return self.select_layout(id),
            Message::SearchChanged(query) => {
                self.search_query = query;
                self.highlighted = 0;
                self.reset_transient_state();
            }
            Message::ClearSearch => {
                self.search_query.clear();
                self.highlighted = 0;
                self.reset_transient_state();
            }
            Message::MoveHighlight(delta) => {
                if self.rename.is_some() || self.market_picker.is_some() {
                    return None;
                }
                let len = self.filtered_indices().len();
                if len == 0 {
                    return None;
                }
                let current = self.highlighted.min(len - 1) as isize;
                let next = (current + delta).rem_euclid(len as isize);
                self.highlighted = next as usize;
            }
            Message::ActivateHighlighted => {
                if self.rename.is_some() || self.market_picker.is_some() {
                    return None;
                }
                let filtered = self.filtered_indices();
                if filtered.is_empty() {
                    return None;
                }
                let index = self.highlighted.min(filtered.len() - 1);
                let id = self.layouts[filtered[index]].id.unique;
                return self.select_layout(id);
            }
            Message::AddLayout => {
                let new_layout = LayoutId {
                    unique: Uuid::new_v4(),
                    name: self.generate_unique_layout_name(),
                };
                self.insert_layout(new_layout.clone(), Dashboard::empty(new_layout.unique));
                self.reset_switcher_state();
                return Some(Action::Select(new_layout.unique));
            }
            Message::CreateFromPreset(preset) => {
                self.reset_switcher_state();
                return Some(Action::CreateFromPreset(preset));
            }
            Message::CreateFromTemplate {
                template,
                name,
                market,
            } => {
                self.reset_switcher_state();
                return Some(Action::CreateFromTemplate {
                    template,
                    name,
                    market,
                });
            }
            Message::ToggleRowMenu(id) => {
                self.get(id)?;
                self.rename = None;
                self.delete_confirm = None;
                self.market_picker = None;
                self.open_menu = if self.open_menu == Some(id) {
                    None
                } else {
                    Some(id)
                };
            }
            Message::StartRename(id) => {
                if let Some(name) = self.get(id).map(|layout| layout.id.name.clone()) {
                    self.open_menu = None;
                    self.delete_confirm = None;
                    self.market_picker = None;
                    self.rename = Some(RenameState { id, draft: name });
                }
            }
            Message::RenameChanged(draft) => {
                if let Some(rename) = &mut self.rename {
                    rename.draft = draft.chars().take(MAX_WORKSPACE_NAME_CHARS).collect();
                }
            }
            Message::RenameSubmit => {
                let rename = self.rename.take()?;
                let trimmed = rename.draft.trim();
                if !trimmed.is_empty() {
                    let unique_name = self.ensure_unique_name(trimmed, rename.id);
                    if let Some(layout) = self.get_mut(rename.id) {
                        layout.id.name = unique_name;
                    }
                }
                self.open_menu = None;
            }
            Message::RenameCancel => {
                self.rename = None;
                self.open_menu = None;
            }
            Message::ToggleMarketPicker(source) => {
                self.get(source)?;
                self.open_menu = None;
                self.rename = None;
                self.delete_confirm = None;
                if self
                    .market_picker
                    .as_ref()
                    .is_some_and(|picker| picker.source == source)
                {
                    self.market_picker = None;
                } else {
                    self.market_picker = Some(MarketPickerState {
                        source,
                        panel: MiniPanel::new(),
                    });
                }
            }
            Message::MarketPicker(message) => {
                let source = self.market_picker.as_ref()?.source;
                let action = self.market_picker.as_mut()?.panel.update(message);
                if let Some(mini_tickers_list::Action::RowSelected(RowSelection::Switch(ticker))) =
                    action
                {
                    self.market_picker = None;
                    self.open_menu = None;
                    self.rename = None;
                    self.delete_confirm = None;
                    return Some(Action::CloneForMarket { source, ticker });
                }
            }
            Message::RequestDelete(id) => {
                if self.layouts.len() <= 1 || self.get(id).is_none() {
                    return None;
                }
                self.open_menu = None;
                self.rename = None;
                self.market_picker = None;
                self.delete_confirm = Some(id);
            }
            Message::CancelDelete => {
                self.delete_confirm = None;
            }
            Message::ConfirmDelete(id) => {
                if self.delete_confirm != Some(id) {
                    return None;
                }
                self.delete_confirm = None;
                return self.remove_layout(id);
            }
            Message::ExportLayout(id) => {
                if self.get(id).is_some() {
                    self.reset_transient_state();
                    return Some(Action::Export(id));
                }
            }
            Message::ImportLayout => {
                self.reset_transient_state();
                return Some(Action::Import);
            }
            Message::RemoveLayout(id) => return self.remove_layout(id),
            Message::CloneLayout(id) => {
                if self.get(id).is_some() {
                    self.reset_transient_state();
                    return Some(Action::Clone(id));
                }
            }
            Message::ResetToTemplate(id) => {
                if self
                    .get(id)
                    .is_some_and(|layout| layout.template_source.is_some())
                {
                    self.reset_transient_state();
                    return Some(Action::ResetToTemplate(id));
                }
            }
            Message::Reorder(event) => {
                if self.search_query.trim().is_empty() {
                    column_drag::reorder_vec(&mut self.layouts, &event);
                    self.clamp_highlight();
                }
            }
            Message::Dismiss => {
                self.reset_switcher_state();
                return Some(Action::Dismiss);
            }
            Message::BrowseTemplates => {
                self.reset_switcher_state();
                return Some(Action::BrowseTemplates);
            }
            Message::ManageWorkspaces => {
                self.reset_switcher_state();
                return Some(Action::ManageWorkspaces);
            }
        }

        None
    }

    pub fn view<'a>(&'a self, tickers: &'a TickersTable) -> Element<'a, Message> {
        responsive(move |available| self.panel_view(tickers, available)).into()
    }

    fn panel_view<'a>(
        &'a self,
        tickers: &'a TickersTable,
        available: iced::Size,
    ) -> Element<'a, Message> {
        let is_picker = self.is_selecting_market();
        let preferred_width = if is_picker {
            MARKET_PICKER_WIDTH
        } else {
            DROPDOWN_WIDTH
        };
        let width = preferred_width.min(available.width.max(240.0));
        let max_list_height =
            (available.height - PANEL_FIXED_HEIGHT - PANEL_VERTICAL_PADDING * 2.0)
                .clamp(96.0, MAX_LIST_HEIGHT);

        let header = row![
            text("Workspaces")
                .font(style::UI_FONT_SEMIBOLD)
                .size(style::text_size::SECTION)
                .style(style::title_text),
            space::horizontal(),
            button(
                text("+ New")
                    .font(style::UI_FONT_MEDIUM)
                    .size(style::text_size::SMALL)
            )
            .padding(padding::top(4).bottom(4).left(8).right(8))
            .style(style::controls::standard_button)
            .on_press(Message::AddLayout),
        ]
        .align_y(Alignment::Center);

        let mut content = column![header].spacing(8);

        if is_picker {
            content = content.push(self.market_picker_view(tickers, available));
        } else {
            content = content.push(self.search_view());
            content = content.push(self.list_view(max_list_height));
        }

        let footer = column![
            rule::horizontal(1.0).style(divider_style),
            row![
                button(
                    text("Browse templates")
                        .font(style::UI_FONT_MEDIUM)
                        .size(style::text_size::SMALL)
                )
                .width(Length::Fill)
                .padding(padding::top(6).bottom(6).left(8).right(8))
                .style(style::controls::standard_button)
                .on_press(Message::BrowseTemplates),
                button(
                    text("Manage workspaces")
                        .font(style::UI_FONT_MEDIUM)
                        .size(style::text_size::SMALL)
                )
                .width(Length::Fill)
                .padding(padding::top(6).bottom(6).left(8).right(8))
                .style(style::controls::standard_button)
                .on_press(Message::ManageWorkspaces),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        ]
        .spacing(8);

        container(column![content, footer].spacing(10))
            .width(Length::Fixed(width))
            .padding(PANEL_VERTICAL_PADDING)
            .style(panel_style)
            .into()
    }

    fn search_view<'a>(&'a self) -> Element<'a, Message> {
        let input = text_input("Search workspaces...", &self.search_query)
            .on_input(Message::SearchChanged)
            .padding(padding::top(6).bottom(6).left(10).right(10))
            .style(style::controls::text_input)
            .width(Length::Fill);
        let mut search_row = row![input].spacing(4).align_y(Alignment::Center);

        if !self.search_query.is_empty() {
            search_row = search_row.push(
                button(style::icon_text(style::Icon::Close, style::sizing::ICON_XS))
                    .width(Length::Fixed(28.0))
                    .height(Length::Fixed(28.0))
                    .padding(0)
                    .style(|theme, status| style::controls::icon_button(theme, status, false))
                    .on_press(Message::ClearSearch),
            );
        }
        search_row.into()
    }

    fn list_view<'a>(&'a self, max_list_height: f32) -> Element<'a, Message> {
        let filtered = self.filtered_indices();
        if filtered.is_empty() {
            return container(
                column![
                    text("No matching workspaces")
                        .font(style::UI_FONT_MEDIUM)
                        .size(style::text_size::BODY)
                        .style(style::secondary_text),
                    button(
                        text("Clear")
                            .font(style::UI_FONT_MEDIUM)
                            .size(style::text_size::SMALL)
                    )
                    .padding(padding::top(4).bottom(4).left(8).right(8))
                    .style(style::controls::standard_button)
                    .on_press(Message::ClearSearch),
                ]
                .spacing(8)
                .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .height(Length::Fixed(96.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into();
        }

        let active_highlight = self.highlighted.min(filtered.len() - 1);
        let rows: Vec<Element<'a, Message>> = filtered
            .iter()
            .enumerate()
            .map(|(filtered_index, &layout_index)| {
                let layout = &self.layouts[layout_index];
                let is_active = self.active_layout_id == Some(layout.id.unique);
                self.workspace_row(layout, is_active, filtered_index == active_highlight)
            })
            .collect();

        let menu_extra = if self.delete_confirm.is_some() {
            DELETE_EXTRA_HEIGHT
        } else if self.open_menu.is_some() {
            MENU_EXTRA_HEIGHT
        } else {
            0.0
        };
        let desired_height = filtered.len() as f32 * ROW_HEIGHT
            + filtered.len().saturating_sub(1) as f32 * 4.0
            + menu_extra;
        let list_height = desired_height.min(max_list_height).max(ROW_HEIGHT);

        let list: Element<'a, Message> = if self.search_query.trim().is_empty() {
            column_drag::Column::with_children(rows)
                .width(Length::Fill)
                .on_drag(Message::Reorder)
                .spacing(4)
                .into()
        } else {
            column(rows).spacing(4).width(Length::Fill).into()
        };
        scrollable::Scrollable::with_direction(
            list,
            scrollable::Direction::Vertical(
                scrollable::Scrollbar::new().width(6).scroller_width(4),
            ),
        )
        .height(Length::Fixed(list_height))
        .into()
    }

    fn market_picker_view<'a>(
        &'a self,
        tickers: &'a TickersTable,
        available: iced::Size,
    ) -> Element<'a, Message> {
        let Some(picker) = &self.market_picker else {
            return space::horizontal().into();
        };
        let source_name = self
            .get(picker.source)
            .map(|layout| layout.id.name.as_str())
            .unwrap_or("workspace");
        let picker_height = (available.height - 190.0).clamp(140.0, 320.0);

        column![
            row![
                button(
                    text("Back")
                        .font(style::UI_FONT_MEDIUM)
                        .size(style::text_size::SMALL)
                )
                .padding(padding::top(4).bottom(4).left(8).right(8))
                .style(style::controls::standard_button)
                .on_press(Message::ToggleMarketPicker(picker.source)),
                space::horizontal(),
                text("Duplicate with another market")
                    .font(style::UI_FONT_SEMIBOLD)
                    .size(style::text_size::SMALL)
                    .style(style::title_text),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            text(format!(
                "Choose a market for a copy of \"{source_name}\". GEX panes stay unsupported when the market has no options source."
            ))
            .size(style::text_size::SMALL)
            .style(style::secondary_text),
            container(picker.panel.view(tickers, None, None).map(Message::MarketPicker))
                .height(Length::Fixed(picker_height))
                .clip(true),
        ]
        .spacing(8)
        .into()
    }

    fn workspace_row<'a>(
        &'a self,
        layout: &'a Layout,
        is_active: bool,
        is_highlighted: bool,
    ) -> Element<'a, Message> {
        let id = layout.id.unique;
        let is_renaming = self.rename.as_ref().is_some_and(|rename| rename.id == id);
        let is_menu_open = self.open_menu == Some(id);
        let is_deleting = self.delete_confirm == Some(id);
        let rename = self.rename.as_ref().filter(|rename| rename.id == id);

        let preview =
            workspace_preview::view(layout.dashboard.layout_preview(), 64.0, 42.0, is_active);

        let mut top_row = row![].align_y(Alignment::Center).width(Length::Fill);

        if let Some(rename) = rename {
            let input = text_input("Workspace name", &rename.draft)
                .on_input(Message::RenameChanged)
                .on_submit(Message::RenameSubmit)
                .padding(padding::top(5).bottom(5).left(8).right(8))
                .style(style::controls::text_input)
                .width(Length::Fill);
            let rename_row = container(
                row![
                    preview,
                    input,
                    button(
                        text("Save")
                            .font(style::UI_FONT_MEDIUM)
                            .size(style::text_size::SMALL)
                    )
                    .padding(padding::top(4).bottom(4).left(7).right(7))
                    .style(style::controls::standard_button)
                    .on_press(Message::RenameSubmit),
                    button(
                        text("Cancel")
                            .font(style::UI_FONT_MEDIUM)
                            .size(style::text_size::SMALL)
                    )
                    .padding(padding::top(4).bottom(4).left(7).right(7))
                    .style(style::controls::standard_button)
                    .on_press(Message::RenameCancel),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .height(Length::Fixed(ROW_CONTENT_HEIGHT))
            .padding(padding::left(10).right(8))
            .align_y(Alignment::Center);
            top_row = top_row.push(rename_row);
        } else {
            let meta = column![
                text(layout.id.name.clone())
                    .font(style::UI_FONT_MEDIUM)
                    .size(style::text_size::BODY)
                    .style(|theme| iced::widget::text::Style {
                        color: Some(UiTokens::from_theme(theme).text_primary),
                    }),
                text(workspace_subtitle(layout))
                    .size(style::text_size::SMALL)
                    .style(|theme| iced::widget::text::Style {
                        color: Some(UiTokens::from_theme(theme).text_secondary),
                    }),
            ]
            .spacing(2)
            .width(Length::Fill)
            .align_x(Alignment::Start);

            let mut row_content = row![preview, meta]
                .spacing(10)
                .align_y(Alignment::Center)
                .padding(padding::top(7).bottom(7).left(10).right(4));

            if is_active {
                row_content = row_content.push(
                    container(style::icons::ui_icon_styled(
                        UiIcon::Check,
                        style::sizing::ICON_SM,
                        |theme| UiTokens::from_theme(theme).accent,
                    ))
                    .width(Length::Fixed(18.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
                );
            }

            let mut main_button = button(row_content)
                .width(Length::Fill)
                .height(Length::Fixed(ROW_CONTENT_HEIGHT))
                .padding(0)
                .style(move |theme, status| row_main_button_style(theme, status, is_active));
            if !is_active {
                main_button = main_button.on_press(Message::SelectActive(id));
            }

            let ellipsis_button = button(
                text("...")
                    .font(style::UI_FONT_SEMIBOLD)
                    .size(style::text_size::BODY)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fixed(28.0))
            .height(Length::Fixed(28.0))
            .padding(0)
            .style(move |theme, status| style::controls::icon_button(theme, status, is_menu_open))
            .on_press(Message::ToggleRowMenu(id));

            top_row = top_row.push(main_button).push(
                container(ellipsis_button)
                    .padding(padding::right(6))
                    .align_y(Alignment::Center),
            );
        }

        let mut outer_content = column![top_row].spacing(0).width(Length::Fill);

        if is_deleting && !is_renaming {
            outer_content = outer_content.push(delete_confirmation(layout));
        } else if is_menu_open && !is_renaming {
            outer_content = outer_content.push(self.row_menu(layout));
        }

        container(outer_content)
            .width(Length::Fill)
            .style(move |theme| {
                row_surface_style(
                    theme,
                    is_active,
                    is_highlighted,
                    is_menu_open || is_deleting || is_renaming,
                )
            })
            .into()
    }

    fn row_menu<'a>(&'a self, layout: &'a Layout) -> Element<'a, Message> {
        let id = layout.id.unique;
        let mut menu = column![
            rule::horizontal(1.0).style(divider_style),
            menu_item(UiIcon::Edit, "Rename", Message::StartRename(id), false),
            menu_item(UiIcon::Copy, "Duplicate", Message::CloneLayout(id), false),
            menu_item(
                UiIcon::Globe,
                "Duplicate with another market",
                Message::ToggleMarketPicker(id),
                false,
            ),
            menu_item(UiIcon::Download, "Export", Message::ExportLayout(id), false),
        ]
        .spacing(2);

        if self.layouts.len() > 1 {
            menu = menu.push(menu_item(
                UiIcon::Trash,
                "Delete",
                Message::RequestDelete(id),
                true,
            ));
        } else {
            let delete_button = button(
                row![
                    style::icons::ui_icon(UiIcon::Trash, style::sizing::ICON_SM),
                    text("Delete")
                        .font(style::UI_FONT_MEDIUM)
                        .size(style::text_size::SMALL),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(padding::top(6).bottom(6).left(8).right(8))
            .style(style::controls::danger_button);
            menu = menu
                .push(crate::widget::tooltip(
                    delete_button,
                    Some("At least one workspace is required"),
                    TooltipPosition::Right,
                ))
                .push(
                    text("At least one workspace is required")
                        .size(style::text_size::META)
                        .style(style::muted_text),
                );
        }

        container(menu)
            .padding(padding::top(4).bottom(8).left(8).right(8))
            .into()
    }
}

fn delete_confirmation<'a>(layout: &'a Layout) -> Element<'a, Message> {
    let id = layout.id.unique;
    container(
        column![
            rule::horizontal(1.0).style(divider_style),
            text(format!(
                "Delete \"{}\"? This cannot be undone.",
                layout.id.name
            ))
            .size(style::text_size::SMALL)
            .style(style::secondary_text),
            row![
                space::horizontal(),
                button(
                    text("Cancel")
                        .font(style::UI_FONT_MEDIUM)
                        .size(style::text_size::SMALL)
                )
                .padding(padding::top(4).bottom(4).left(8).right(8))
                .style(style::controls::standard_button)
                .on_press(Message::CancelDelete),
                button(
                    text("Delete")
                        .font(style::UI_FONT_MEDIUM)
                        .size(style::text_size::SMALL)
                )
                .padding(padding::top(4).bottom(4).left(8).right(8))
                .style(style::controls::danger_button)
                .on_press(Message::ConfirmDelete(id)),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        ]
        .spacing(6),
    )
    .padding(padding::top(4).bottom(8).left(12).right(10))
    .into()
}

fn menu_item<'a>(
    icon: UiIcon,
    label: &'a str,
    message: Message,
    danger: bool,
) -> Element<'a, Message> {
    button(
        row![
            style::icons::ui_icon(icon, style::sizing::ICON_SM),
            text(label)
                .font(style::UI_FONT_MEDIUM)
                .size(style::text_size::SMALL),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(padding::top(6).bottom(6).left(8).right(8))
    .style(move |theme, status| {
        if danger {
            style::controls::danger_button(theme, status)
        } else {
            let mut style = style::controls::ghost_button(theme, status, false);
            style.text_color = UiTokens::from_theme(theme).text_primary;
            style
        }
    })
    .on_press(message)
    .into()
}

fn workspace_market_ticker(layout: &Layout) -> Option<exchange::Ticker> {
    layout
        .market
        .or_else(|| layout.dashboard.workspace_market().map(|info| info.ticker))
}

fn layout_matches_query(layout: &Layout, query: &str) -> bool {
    if layout.id.name.to_lowercase().contains(query) {
        return true;
    }
    let Some(ticker) = workspace_market_ticker(layout) else {
        return false;
    };
    let (symbol, _) = ticker.display_symbol_and_type();
    if symbol.to_lowercase().contains(query) {
        return true;
    }
    let exchange = ticker.exchange.to_string().to_lowercase();
    let venue = ticker.exchange.venue().to_string().to_lowercase();
    exchange.contains(query) || venue.contains(query)
}

pub(crate) fn workspace_subtitle(layout: &Layout) -> String {
    let pane_count = layout.dashboard.panes.len();
    let panel_label = if pane_count == 1 { "panel" } else { "panels" };
    match workspace_market_ticker(layout) {
        Some(ticker) => {
            let (symbol, market_kind) = ticker.display_symbol_and_type();
            let market_tag = match market_kind {
                exchange::adapter::MarketKind::Spot => "SPOT",
                exchange::adapter::MarketKind::LinearPerps
                | exchange::adapter::MarketKind::InversePerps => "PERP",
            };
            format!(
                "{symbol} {market_tag} · {} · {pane_count} {panel_label}",
                ticker.exchange.venue()
            )
        }
        None => format!("Blank · {pane_count} {panel_label}"),
    }
}

fn market_short_label(ticker: exchange::Ticker) -> String {
    let (symbol, _) = ticker.display_symbol_and_type();
    for suffix in ["USDT", "USDC", "BUSD", "USD", "PERP"] {
        if let Some(stripped) = symbol.strip_suffix(suffix)
            && !stripped.is_empty()
        {
            return stripped.to_string();
        }
    }
    if symbol.is_empty() {
        "Workspace".to_string()
    } else {
        symbol
    }
}

pub fn suggested_template_name(base_name: &str, market: Option<exchange::TickerInfo>) -> String {
    match market {
        Some(info) => suggested_market_name(base_name, info.ticker),
        None => {
            let base = base_name.trim();
            let base = if base.is_empty() { "Workspace" } else { base };
            base.chars().take(MAX_WORKSPACE_NAME_CHARS).collect()
        }
    }
}

fn suggested_market_name(base_name: &str, ticker: exchange::Ticker) -> String {
    let base = base_name.split(" — ").next().unwrap_or(base_name).trim();
    let base = if base.is_empty() { "Workspace" } else { base };
    let symbol = market_short_label(ticker);
    let suffix = format!(" — {symbol}");
    let max_base_chars = MAX_WORKSPACE_NAME_CHARS.saturating_sub(suffix.chars().count());
    let truncated_base: String = base.chars().take(max_base_chars).collect();
    format!(
        "{trimmed_base}{suffix}",
        trimmed_base = truncated_base.trim_end()
    )
}

fn panel_style(theme: &Theme) -> container::Style {
    let tokens = UiTokens::from_theme(theme);
    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(
            Color {
                a: 0.99,
                ..tokens.overlay_bg
            }
            .into(),
        ),
        border: Border {
            width: 1.0,
            radius: style::radius::LG.into(),
            color: tokens.border_strong,
        },
        shadow: Shadow {
            offset: Vector { x: 0.0, y: 8.0 },
            blur_radius: 24.0,
            color: Color::BLACK.scale_alpha(if tokens.is_dark { 0.55 } else { 0.2 }),
        },
        ..Default::default()
    }
}

fn row_surface_style(
    theme: &Theme,
    is_active: bool,
    is_highlighted: bool,
    expanded: bool,
) -> container::Style {
    let tokens = UiTokens::from_theme(theme);
    let (background, border_color) = if is_active {
        (
            Some(iced::Background::Color(tokens.accent_subtle)),
            tokens.accent.scale_alpha(0.7),
        )
    } else if is_highlighted || expanded {
        (
            Some(iced::Background::Color(tokens.hover_surface)),
            tokens.border_strong,
        )
    } else {
        (None, Color::TRANSPARENT)
    };

    container::Style {
        text_color: Some(tokens.text_primary),
        background,
        border: Border {
            width: 1.0,
            radius: style::radius::MD.into(),
            color: border_color,
        },
        ..Default::default()
    }
}

fn row_main_button_style(theme: &Theme, status: button::Status, is_active: bool) -> button::Style {
    let tokens = UiTokens::from_theme(theme);
    let background: Option<iced::Background> = if is_active {
        None
    } else {
        match status {
            button::Status::Hovered => Some(iced::Background::Color(tokens.hover_surface)),
            button::Status::Pressed => Some(iced::Background::Color(tokens.control_active_bg)),
            _ => None,
        }
    };
    button::Style {
        text_color: tokens.text_primary,
        background,
        border: Border {
            radius: style::radius::SM.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn divider_style(theme: &Theme) -> rule::Style {
    rule::Style {
        color: UiTokens::from_theme(theme).divider,
        radius: iced::border::Radius::default(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use exchange::{Ticker, TickerInfo, adapter::Exchange};

    fn layout_id(name: &str) -> LayoutId {
        LayoutId {
            unique: Uuid::new_v4(),
            name: name.into(),
        }
    }

    fn add_layout(manager: &mut LayoutManager, name: &str, market: Option<Ticker>) -> Uuid {
        let id = layout_id(name);
        let unique = id.unique;
        manager.insert_layout_with_context(id, Dashboard::empty(unique), market, None);
        unique
    }

    #[test]
    fn create_from_template_message_emits_matching_action() {
        let mut manager = LayoutManager::new();
        let eth = TickerInfo::new(
            Ticker::new("ETHUSDT", Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        );
        let action = manager.update(Message::CreateFromTemplate {
            template: data::layout::WorkspaceTemplateId::FullWorkspace,
            name: "Full Workspace — ETH".to_string(),
            market: Some(eth),
        });
        match action {
            Some(Action::CreateFromTemplate {
                template,
                name,
                market,
            }) => {
                assert_eq!(template, data::layout::WorkspaceTemplateId::FullWorkspace);
                assert_eq!(name, "Full Workspace — ETH");
                assert_eq!(market, Some(eth));
            }
            _ => panic!("expected CreateFromTemplate action"),
        }
    }

    #[test]
    fn new_layout_dashboard_uses_layout_id_and_starts_with_one_pane() {
        let manager = LayoutManager::new();
        let layout = &manager.layouts[0];

        assert_eq!(layout.dashboard.layout_id(), layout.id.unique);
        assert_eq!(layout.dashboard.panes.len(), 1);
    }

    #[test]
    fn search_filters_by_name_symbol_exchange_and_reports_no_matches() {
        let mut manager = LayoutManager::new();
        let _flow = add_layout(
            &mut manager,
            "Scalping Flow",
            Some(Ticker::new("ETHUSDT", Exchange::BinanceLinear)),
        );
        let swing = add_layout(
            &mut manager,
            "Swing Desk",
            Some(Ticker::new("SOLUSDT", Exchange::BybitLinear)),
        );

        manager.update(Message::SearchChanged("swing".into()));
        let filtered = manager.filtered_indices();
        assert_eq!(filtered.len(), 1);
        assert_eq!(manager.layouts[filtered[0]].id.unique, swing);

        manager.update(Message::SearchChanged("ETHUSDT".into()));
        let filtered = manager.filtered_indices();
        assert_eq!(filtered.len(), 1);
        assert_eq!(manager.layouts[filtered[0]].id.name, "Scalping Flow");

        manager.update(Message::SearchChanged("bybit".into()));
        let filtered = manager.filtered_indices();
        assert_eq!(filtered.len(), 1);
        assert_eq!(manager.layouts[filtered[0]].id.unique, swing);

        manager.update(Message::SearchChanged("missing".into()));
        assert!(manager.filtered_indices().is_empty());

        manager.update(Message::ClearSearch);
        assert!(manager.search_query.is_empty());
        assert_eq!(manager.filtered_indices().len(), manager.layouts.len());
    }

    #[test]
    fn keyboard_navigation_moves_highlight_and_activates_filtered_workspace() {
        let mut manager = LayoutManager::new();
        let flow = add_layout(
            &mut manager,
            "Scalping Flow",
            Some(Ticker::new("ETHUSDT", Exchange::BinanceLinear)),
        );
        let swing = add_layout(
            &mut manager,
            "Swing Flow",
            Some(Ticker::new("SOLUSDT", Exchange::BybitLinear)),
        );

        manager.update(Message::SearchChanged("flow".into()));
        assert_eq!(manager.filtered_indices().len(), 2);
        assert_eq!(manager.highlighted, 0);

        manager.update(Message::MoveHighlight(1));
        assert_eq!(manager.highlighted, 1);
        manager.update(Message::MoveHighlight(1));
        assert_eq!(manager.highlighted, 0);
        manager.update(Message::MoveHighlight(-1));
        assert_eq!(manager.highlighted, 1);

        let action = manager.update(Message::ActivateHighlighted);
        assert!(matches!(action, Some(Action::Select(id)) if id == swing));
        assert_ne!(flow, swing);
        assert!(manager.search_query.is_empty());
        assert_eq!(manager.active_layout_id, Some(manager.layouts[0].id.unique));
    }

    #[test]
    fn escape_dismisses_transients_in_hierarchy_before_switcher_close() {
        let mut manager = LayoutManager::new();
        let id = manager.layouts[0].id.unique;

        manager.update(Message::ToggleRowMenu(id));
        manager.update(Message::ToggleMarketPicker(id));
        assert!(manager.is_selecting_market());
        assert!(manager.open_menu.is_none());
        assert!(manager.handle_escape());
        assert!(!manager.is_selecting_market());

        manager.update(Message::ToggleRowMenu(id));
        assert_eq!(manager.open_menu, Some(id));
        assert!(manager.handle_escape());
        assert!(manager.open_menu.is_none());
        assert!(!manager.handle_escape());

        manager.update(Message::StartRename(id));
        assert!(manager.rename.is_some());
        assert!(manager.handle_escape());
        assert!(manager.rename.is_none());
    }

    #[test]
    fn deleting_inactive_workspace_keeps_active_layout() {
        let mut manager = LayoutManager::new();
        let active = manager.active_layout_id.unwrap();
        let inactive = add_layout(
            &mut manager,
            "Swing Desk",
            Some(Ticker::new("SOLUSDT", Exchange::BybitLinear)),
        );

        let action = manager.update(Message::RemoveLayout(inactive));
        assert!(matches!(
            action,
            Some(Action::Deleted {
                removed,
                next_active: None
            }) if removed == inactive
        ));
        assert_eq!(manager.active_layout_id, Some(active));
        assert!(manager.get(inactive).is_none());
    }

    #[test]
    fn deleting_active_workspace_switches_to_adjacent_workspace() {
        let mut manager = LayoutManager::new();
        let first = manager.active_layout_id.unwrap();
        let middle = add_layout(
            &mut manager,
            "Middle",
            Some(Ticker::new("ETHUSDT", Exchange::BinanceLinear)),
        );
        let last = add_layout(
            &mut manager,
            "Last",
            Some(Ticker::new("SOLUSDT", Exchange::BybitLinear)),
        );
        manager.set_active_layout(middle).unwrap();

        let action = manager.update(Message::RemoveLayout(middle));
        assert!(matches!(
            action,
            Some(Action::Deleted {
                removed,
                next_active: Some(next)
            }) if removed == middle && next == first
        ));
        assert_eq!(manager.active_layout_id, Some(first));
        assert!(manager.get(last).is_some());

        manager.set_active_layout(first).unwrap();
        let action = manager.update(Message::RemoveLayout(first));
        assert!(matches!(
            action,
            Some(Action::Deleted {
                removed,
                next_active: Some(next)
            }) if removed == first && next == last
        ));
        assert_eq!(manager.active_layout_id, Some(last));
    }

    #[test]
    fn last_workspace_cannot_be_deleted() {
        let mut manager = LayoutManager::new();
        let active = manager.active_layout_id.unwrap();

        assert!(manager.update(Message::RequestDelete(active)).is_none());
        assert!(manager.delete_confirm.is_none());
        assert!(manager.update(Message::RemoveLayout(active)).is_none());
        assert!(manager.update(Message::ConfirmDelete(active)).is_none());
        assert_eq!(manager.layouts.len(), 1);
        assert_eq!(manager.active_layout_id, Some(active));
    }

    #[test]
    fn contextual_menu_is_exclusive_per_row() {
        let mut manager = LayoutManager::new();
        let first = manager.active_layout_id.unwrap();
        let second = add_layout(
            &mut manager,
            "Swing Desk",
            Some(Ticker::new("SOLUSDT", Exchange::BybitLinear)),
        );

        manager.update(Message::ToggleRowMenu(first));
        assert_eq!(manager.open_menu, Some(first));
        manager.update(Message::ToggleRowMenu(second));
        assert_eq!(manager.open_menu, Some(second));
        manager.update(Message::ToggleRowMenu(second));
        assert!(manager.open_menu.is_none());
    }

    #[test]
    fn suggested_market_name_replaces_prior_market_and_deduplicates() {
        let eth = Ticker::new("ETHUSDT", Exchange::BinanceLinear);
        assert_eq!(
            suggested_market_name("Full Workspace — BTC", eth),
            "Full Workspace — ETH"
        );
        assert_eq!(
            suggested_market_name("Full Workspace", eth),
            "Full Workspace — ETH"
        );
        assert_eq!(
            suggested_market_name("Options Intelligence — ETH", eth),
            "Options Intelligence — ETH"
        );

        let mut manager = LayoutManager::new();
        let source = add_layout(
            &mut manager,
            "Full Workspace — BTC",
            Some(Ticker::new("BTCUSDT", Exchange::BinanceLinear)),
        );
        add_layout(&mut manager, "Full Workspace — ETH", Some(eth));
        let new_id = Uuid::new_v4();
        assert_eq!(
            manager.suggested_clone_name(source, eth, new_id),
            "Full Workspace — ETH (2)"
        );
    }

    #[test]
    fn long_names_are_limited_to_36_chars_on_boundaries() {
        let manager = LayoutManager::new();
        let long = "Options Intelligence Workspace With A Very Long Name";
        let id = Uuid::new_v4();
        let name = manager.ensure_unique_name(long, id);
        assert!(name.chars().count() <= MAX_WORKSPACE_NAME_CHARS);
        assert!(name.chars().count() == MAX_WORKSPACE_NAME_CHARS);
        assert!(name.is_char_boundary(name.len()));

        let source = manager.layouts[0].id.unique;
        let eth_name = manager.suggested_clone_name(
            source,
            Ticker::new("ETHUSDT", Exchange::BinanceLinear),
            id,
        );
        assert!(eth_name.chars().count() <= MAX_WORKSPACE_NAME_CHARS);
    }

    #[test]
    fn market_picker_clone_works_for_inactive_source() {
        let mut manager = LayoutManager::new();
        let source = add_layout(
            &mut manager,
            "Swing Desk",
            Some(Ticker::new("BTCUSDT", Exchange::BinanceLinear)),
        );
        let sol = TickerInfo::new(
            Ticker::new("SOLUSDT", Exchange::BybitLinear),
            0.01,
            0.001,
            None,
        );

        manager.update(Message::ToggleRowMenu(source));
        manager.update(Message::ToggleMarketPicker(source));
        assert!(manager.is_selecting_market());
        manager.update(Message::MarketPicker(
            mini_tickers_list::Message::SearchChanged("SOLUSDT".into()),
        ));
        let action = manager.update(Message::MarketPicker(
            mini_tickers_list::Message::RowSelected(RowSelection::Switch(sol)),
        ));
        assert!(matches!(
            action,
            Some(Action::CloneForMarket { source: id, ticker }) if id == source && ticker == sol
        ));
        assert!(!manager.is_selecting_market());
        assert!(manager.open_menu.is_none());
    }
}
