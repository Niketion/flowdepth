use super::KlineChart;
use crate::chart::{DrawingMessage, Interaction, Message};
use data::chart::{Basis, kline::drawing::*};
use exchange::{UnixMs, unit::Price};
use iced::widget::canvas;
use iced::{Point, Rectangle, Vector, mouse};
use iced_core::mouse::{Click, click};

mod geometry;
mod render;
mod ui;

#[cfg(test)]
use crate::chart::Chart;
#[cfg(test)]
use geometry::drawing_canvas_center;
use geometry::{price_label, resize_geometry, sanitize_volume_profile_config, translate_geometry};
#[cfg(test)]
use iced::Theme;
#[cfg(test)]
use ui::{
    DrawingRailControlKind, category_chevron_color, category_tooltip_label,
    rail_tooltips_suppressed, tool_tooltip_label,
};

pub const DRAWING_TOOLBAR_WIDTH: f32 = 36.0;

#[derive(Debug, Clone)]
pub(super) enum Draft {
    TwoPoint {
        tool: DrawingTool,
        first: DrawingAnchor,
        preview: DrawingAnchor,
    },
    Freehand {
        points: Vec<DrawingAnchor>,
    },
    Text {
        anchor: DrawingAnchor,
        value: String,
    },
    Moving {
        id: u64,
        original: DrawingGeometry,
        start: DrawingAnchor,
    },
    Resizing {
        id: u64,
        original: DrawingGeometry,
        start_screen: Point,
        handle: u8,
        original_text_scale: f32,
    },
}

pub(super) struct DrawingState {
    pub active_tool: DrawingTool,
    pub favorite_tools: Vec<DrawingTool>,
    pub open_category_menu: Option<DrawingToolCategory>,
    pub category_recent_tools: [(DrawingToolCategory, DrawingTool); 4],
    pub drawings: Vec<Drawing>,
    pub selected: Option<u64>,
    pub draft: Option<Draft>,
    pub settings_open: bool,
    pub visible: bool,
    pub text_editor_position: Option<Point>,
    pub horizontal_line_price_input: Option<String>,
    pub drawing_list_open: bool,
    pub drawing_list_position: Point,
    pub cache: canvas::Cache,
    #[cfg(test)]
    cache_clears: std::cell::Cell<u64>,
    dragging_drawing_list: bool,
    drag_grab_offset: Option<Point>,
    tool_styles: Vec<(DrawingTool, DrawingStyle)>,
    next_id: u64,
    pub text_input_id: iced::widget::Id,
}

impl DrawingState {
    pub(super) fn clear_cache(&self) {
        self.cache.clear();
        #[cfg(test)]
        self.cache_clears.set(self.cache_clears.get() + 1);
    }

    #[cfg(test)]
    pub(super) fn cache_clear_count(&self) -> u64 {
        self.cache_clears.get()
    }
}

impl Default for DrawingState {
    fn default() -> Self {
        Self {
            active_tool: DrawingTool::Select,
            favorite_tools: Vec::new(),
            open_category_menu: None,
            category_recent_tools: DrawingToolCategory::ALL
                .map(|category| (category, category.default_tool())),
            drawings: Vec::new(),
            selected: None,
            draft: None,
            settings_open: false,
            visible: true,
            text_editor_position: None,
            horizontal_line_price_input: None,
            drawing_list_open: false,
            drawing_list_position: Point::new(48.0, 48.0),
            cache: canvas::Cache::default(),
            #[cfg(test)]
            cache_clears: std::cell::Cell::new(0),
            dragging_drawing_list: false,
            drag_grab_offset: None,
            tool_styles: [
                DrawingTool::Pen,
                DrawingTool::HorizontalLine,
                DrawingTool::VerticalLine,
                DrawingTool::Rectangle,
                DrawingTool::Fibonacci,
                DrawingTool::TrendLine,
                DrawingTool::Text,
                DrawingTool::FixedRangeVolumeProfile,
            ]
            .into_iter()
            .map(|tool| (tool, DrawingStyle::default()))
            .collect(),
            next_id: 1,
            text_input_id: iced::widget::Id::unique(),
        }
    }
}

#[derive(Default)]
pub struct CanvasState {
    pub navigation: Interaction,
    pub previous_click: Option<Click>,
    pub previous_hit: Option<u64>,
}

impl KlineChart {
    const MAX_FIXED_VOLUME_PROFILES: usize = 16;
    const MAX_FIXED_VOLUME_PROFILE_RANGE_MS: u64 = 7 * 24 * 60 * 60_000;
    const MAX_FIXED_VOLUME_PROFILE_CANDLES: usize = 10_000;

    pub(super) fn fixed_volume_profiles(
        &self,
    ) -> Vec<(UnixMs, UnixMs, FixedRangeVolumeProfileConfig)> {
        let Basis::Time(timeframe) = self.chart.basis else {
            return Vec::new();
        };
        if self.drawings.visible {
            self.drawings
                .drawings
                .iter()
                .filter(|drawing| drawing.visible)
                .filter_map(|drawing| {
                    let DrawingGeometry::FixedRangeVolumeProfile { first, second } =
                        drawing.geometry
                    else {
                        return None;
                    };
                    let (from, last) = if first <= second {
                        (first, second)
                    } else {
                        (second, first)
                    };
                    Some((
                        from,
                        last.saturating_add(timeframe.to_milliseconds()),
                        sanitize_volume_profile_config(drawing.style.fixed_range_volume_profile),
                    ))
                })
                .collect()
        } else {
            Vec::new()
        }
    }

    pub fn has_fixed_volume_profiles(&self) -> bool {
        self.fixed_volume_profile_count() > 0
    }

    pub fn fixed_volume_profile_count(&self) -> usize {
        self.drawings
            .drawings
            .iter()
            .filter(|drawing| {
                matches!(
                    drawing.geometry,
                    DrawingGeometry::FixedRangeVolumeProfile { .. }
                )
            })
            .count()
    }

    pub(super) fn fixed_volume_profile_ready(&self, from: UnixMs, to: UnixMs) -> bool {
        let (Basis::Time(timeframe), data::chart::PlotData::TimeBased(timeseries)) =
            (self.chart.basis, &self.data_source)
        else {
            return false;
        };
        let (_, latest) = timeseries.timerange();
        let historical_to =
            super::historical_trade_target_to(latest, timeframe.to_milliseconds(), UnixMs::now());
        let required_to = to.min(historical_to);
        required_to <= from || self.is_trade_range_covered(from, required_to)
    }

    fn fixed_volume_profile_loading(&self, first: UnixMs, second: UnixMs) -> bool {
        let Basis::Time(timeframe) = self.chart.basis else {
            return true;
        };
        let from = first.min(second);
        let to = first
            .max(second)
            .saturating_add(timeframe.to_milliseconds());
        !self.fixed_volume_profile_ready(from, to)
    }

    fn style_for_tool(&self, tool: DrawingTool) -> DrawingStyle {
        self.drawings
            .tool_styles
            .iter()
            .find(|(candidate, _)| *candidate == tool)
            .map(|(_, style)| style.clone())
            .unwrap_or_default()
    }

    fn commit(&mut self, geometry: DrawingGeometry) {
        if matches!(geometry, DrawingGeometry::FixedRangeVolumeProfile { .. })
            && self
                .drawings
                .drawings
                .iter()
                .filter(|drawing| {
                    matches!(
                        drawing.geometry,
                        DrawingGeometry::FixedRangeVolumeProfile { .. }
                    )
                })
                .count()
                >= Self::MAX_FIXED_VOLUME_PROFILES
        {
            self.drawings.active_tool = DrawingTool::Select;
            return;
        }
        let id = self.drawings.next_id;
        self.drawings.next_id = self.drawings.next_id.saturating_add(1);
        let tool = geometry_tool(&geometry);
        self.drawings.drawings.push(Drawing {
            id,
            geometry,
            style: self.style_for_tool(tool),
            visible: true,
        });
        self.drawings.selected = Some(id);
        self.drawings.active_tool = DrawingTool::Select;
        self.chart.cache.clear_all();
        self.drawings.clear_cache();
    }

    pub fn handle_drawing(&mut self, message: &DrawingMessage) -> bool {
        if !matches!(self.kind, data::chart::KlineChartKind::Candles) {
            return false;
        }
        match message {
            DrawingMessage::ToolSelected(tool) => {
                self.drawings.active_tool = *tool;
                if let Some(category) = tool.category()
                    && let Some((_, recent_tool)) = self
                        .drawings
                        .category_recent_tools
                        .iter_mut()
                        .find(|(candidate, _)| *candidate == category)
                {
                    *recent_tool = *tool;
                }
                self.drawings.open_category_menu = None;
                self.drawings.draft = None;
                self.drawings.selected = None;
                self.drawings.settings_open = false;
                self.drawings.horizontal_line_price_input = None;
            }
            DrawingMessage::ToggleCategoryMenu(category) => {
                self.drawings.open_category_menu = match self.drawings.open_category_menu {
                    Some(open) if open == *category => None,
                    _ => Some(*category),
                };
            }
            DrawingMessage::CloseCategoryMenu => {
                self.drawings.open_category_menu = None;
            }
            DrawingMessage::ToggleFavoriteTool(tool) => {
                let _ = toggle_favorite_drawing_tool(&mut self.drawings.favorite_tools, *tool);
            }
            DrawingMessage::PointerPressed(anchor, editor_position) => match self
                .drawings
                .active_tool
            {
                DrawingTool::Select => {
                    self.drawings.selected = None;
                    self.drawings.settings_open = false;
                }
                DrawingTool::HorizontalLine => self.commit(DrawingGeometry::HorizontalLine {
                    price: anchor.price,
                }),
                DrawingTool::VerticalLine => {
                    self.commit(DrawingGeometry::VerticalLine { x: anchor.x })
                }
                DrawingTool::Rectangle
                | DrawingTool::Fibonacci
                | DrawingTool::TrendLine
                | DrawingTool::FixedRangeVolumeProfile => {
                    let mut anchor = *anchor;
                    if self.drawings.active_tool == DrawingTool::FixedRangeVolumeProfile {
                        let Some(time) = self.snap_volume_profile_time(anchor.x) else {
                            return true;
                        };
                        anchor.x = DrawingX::Time(time);
                    }
                    if let Some(Draft::TwoPoint { tool, first, .. }) = self.drawings.draft.take() {
                        let geometry = match tool {
                            DrawingTool::Rectangle => DrawingGeometry::Rectangle {
                                first,
                                second: anchor,
                            },
                            DrawingTool::Fibonacci => DrawingGeometry::Fibonacci {
                                first,
                                second: anchor,
                            },
                            DrawingTool::FixedRangeVolumeProfile => {
                                let DrawingX::Time(first) = first.x else {
                                    return true;
                                };
                                let DrawingX::Time(second) = anchor.x else {
                                    return true;
                                };
                                let Some((first, second)) =
                                    self.normalized_fixed_range(first, second)
                                else {
                                    return true;
                                };
                                DrawingGeometry::FixedRangeVolumeProfile { first, second }
                            }
                            _ => DrawingGeometry::TrendLine {
                                first,
                                second: anchor,
                            },
                        };
                        self.commit(geometry);
                    } else {
                        self.drawings.draft = Some(Draft::TwoPoint {
                            tool: self.drawings.active_tool,
                            first: anchor,
                            preview: anchor,
                        });
                    }
                }
                DrawingTool::Pen => {
                    self.drawings.draft = Some(Draft::Freehand {
                        points: vec![*anchor],
                    });
                }
                DrawingTool::Text => {
                    self.drawings.draft = Some(Draft::Text {
                        anchor: *anchor,
                        value: String::new(),
                    });
                    self.drawings.text_editor_position = Some(*editor_position);
                }
            },
            DrawingMessage::PointerMoved(anchor, screen_point) => {
                let profile_time = self.snap_volume_profile_time(anchor.x);
                match &mut self.drawings.draft {
                    Some(Draft::TwoPoint { tool, preview, .. }) => {
                        *preview = *anchor;
                        if *tool == DrawingTool::FixedRangeVolumeProfile
                            && let Some(time) = profile_time
                        {
                            preview.x = DrawingX::Time(time);
                        }
                    }
                    Some(Draft::Freehand { points })
                        if points.last().is_none_or(|last| last != anchor) =>
                    {
                        points.push(*anchor);
                    }
                    Some(Draft::Moving {
                        original,
                        start,
                        id,
                    }) => {
                        if let Some(drawing) =
                            self.drawings.drawings.iter_mut().find(|d| d.id == *id)
                        {
                            drawing.geometry = translate_geometry(original, *start, *anchor);
                        }
                    }
                    Some(Draft::Resizing {
                        id,
                        original,
                        start_screen,
                        handle,
                        original_text_scale,
                    }) => {
                        if let Some(drawing) =
                            self.drawings.drawings.iter_mut().find(|d| d.id == *id)
                        {
                            drawing.geometry = resize_geometry(original, *anchor, *handle);
                            if matches!(original, DrawingGeometry::Text { .. }) {
                                let distance = (screen_point.x - start_screen.x)
                                    .hypot(screen_point.y - start_screen.y);
                                drawing.style.text_scale = (*original_text_scale
                                    * (1.0 + distance / 120.0))
                                    .clamp(0.4, 8.0);
                            }
                        }
                    }
                    _ => {}
                }
            }
            DrawingMessage::PointerReleased(_) => {
                if let Some(Draft::Freehand { points }) = self.drawings.draft.take() {
                    if points.len() > 1 {
                        self.commit(DrawingGeometry::Freehand { points });
                    } else {
                        self.drawings.active_tool = DrawingTool::Select;
                    }
                }
            }
            DrawingMessage::DoubleClicked(id) | DrawingMessage::OpenDrawingSettings(id) => {
                self.drawings.selected = Some(*id);
                self.drawings.settings_open = true;
                self.drawings.active_tool = DrawingTool::Select;
                self.drawings.horizontal_line_price_input = self
                    .drawings
                    .drawings
                    .iter()
                    .find(|drawing| drawing.id == *id)
                    .and_then(|drawing| match drawing.geometry {
                        DrawingGeometry::HorizontalLine { price } => {
                            Some(price_label(price, self.tick_size().decimal_places()))
                        }
                        _ => None,
                    });
            }
            DrawingMessage::MoveStarted(anchor) => {
                if let Some(id) = self.drawings.selected
                    && let Some(drawing) = self
                        .drawings
                        .drawings
                        .iter()
                        .find(|drawing| drawing.id == id)
                {
                    self.drawings.draft = Some(Draft::Moving {
                        id,
                        original: drawing.geometry.clone(),
                        start: *anchor,
                    });
                }
            }
            DrawingMessage::ResizeStarted(_anchor, screen_point, handle) => {
                if let Some(id) = self.drawings.selected
                    && let Some(drawing) = self
                        .drawings
                        .drawings
                        .iter()
                        .find(|drawing| drawing.id == id)
                {
                    self.drawings.draft = Some(Draft::Resizing {
                        id,
                        original: drawing.geometry.clone(),
                        start_screen: *screen_point,
                        handle: *handle,
                        original_text_scale: drawing.style.text_scale,
                    });
                }
            }
            DrawingMessage::MoveFinished => {
                if matches!(
                    self.drawings.draft,
                    Some(Draft::Moving { .. }) | Some(Draft::Resizing { .. })
                ) {
                    self.drawings.draft = None;
                    self.normalize_fixed_range_drawings();
                }
            }
            DrawingMessage::CancelOrCommit => {
                if self.drawings.open_category_menu.is_some() {
                    self.drawings.open_category_menu = None;
                } else {
                    match self.drawings.draft.take() {
                        Some(Draft::Text { anchor, value }) if !value.trim().is_empty() => self
                            .commit(DrawingGeometry::Text {
                                anchor,
                                content: value,
                            }),
                        Some(Draft::Moving { .. })
                        | Some(Draft::Resizing { .. })
                        | Some(Draft::TwoPoint { .. })
                        | Some(Draft::Freehand { .. })
                        | Some(Draft::Text { .. }) => {}
                        None => {
                            self.drawings.selected = None;
                            self.drawings.settings_open = false;
                        }
                    }
                }
            }
            DrawingMessage::TextChanged(value) => {
                if let Some(Draft::Text {
                    value: draft_value, ..
                }) = &mut self.drawings.draft
                {
                    *draft_value = value.clone();
                }
            }
            DrawingMessage::TextCommitted => {
                if let Some(Draft::Text { anchor, value }) = self.drawings.draft.take()
                    && !value.trim().is_empty()
                {
                    self.commit(DrawingGeometry::Text {
                        anchor,
                        content: value,
                    });
                }
                self.drawings.text_editor_position = None;
            }
            DrawingMessage::HorizontalLinePriceChanged(value) => {
                self.drawings.horizontal_line_price_input = Some(value.clone());
            }
            DrawingMessage::CommitHorizontalLinePrice => {
                let Some(input) = self.drawings.horizontal_line_price_input.as_deref() else {
                    return true;
                };
                let Some(value) = parse_horizontal_line_price(input) else {
                    return true;
                };
                let price = Price::from_f64(value).round_to_step(self.tick_size());
                let decimals = self.tick_size().decimal_places();
                if let Some(drawing) = self.drawings.drawings.iter_mut().find(|drawing| {
                    Some(drawing.id) == self.drawings.selected
                        && matches!(drawing.geometry, DrawingGeometry::HorizontalLine { .. })
                }) {
                    drawing.geometry = DrawingGeometry::HorizontalLine { price };
                    self.drawings.horizontal_line_price_input = Some(price_label(price, decimals));
                }
            }
            DrawingMessage::CloseSettings => {
                self.drawings.settings_open = false;
                self.drawings.horizontal_line_price_input = None;
            }
            DrawingMessage::DeleteSelected => {
                if let Some(id) = self.drawings.selected {
                    self.drawings.drawings.retain(|drawing| drawing.id != id);
                }
                self.drawings.selected = None;
                self.drawings.settings_open = false;
                self.drawings.horizontal_line_price_input = None;
            }
            DrawingMessage::DeleteDrawing(id) => {
                self.drawings.drawings.retain(|drawing| drawing.id != *id);
                if self.drawings.selected == Some(*id) {
                    self.drawings.selected = None;
                    self.drawings.settings_open = false;
                }
                if self.drawings.drawings.is_empty() {
                    self.drawings.drawing_list_open = false;
                }
            }
            DrawingMessage::ToggleDrawingsVisibility => {
                self.drawings.visible = !self.drawings.visible;
                self.drawings.selected = None;
                self.drawings.settings_open = false;
                self.drawings.draft = None;
                self.drawings.text_editor_position = None;
            }
            DrawingMessage::ClearAllDrawings => {
                self.drawings.drawings.clear();
                self.drawings.drawing_list_open = false;
                self.drawings.selected = None;
                self.drawings.settings_open = false;
                self.drawings.draft = None;
                self.drawings.active_tool = DrawingTool::Select;
                self.drawings.text_editor_position = None;
            }
            DrawingMessage::SetColor(color) => self.modify_selected_style(|style| {
                style.color = *color;
                style.fill_color = *color;
            }),
            DrawingMessage::SetStrokeWidth(value) => {
                self.modify_selected_style(|style| style.stroke_width = *value)
            }
            DrawingMessage::SetOpacity(value) => {
                self.modify_selected_style(|style| style.opacity = *value)
            }
            DrawingMessage::SetFillOpacity(value) => {
                self.modify_selected_style(|style| style.fill_opacity = *value)
            }
            DrawingMessage::SetTextSize(value) => {
                self.modify_selected_style(|style| style.text_size = *value)
            }
            DrawingMessage::ToggleLabels(value) => {
                self.modify_selected_style(|style| style.show_labels = *value)
            }
            DrawingMessage::ToggleFibonacciLevel(index) => self.modify_selected_style(|style| {
                if let Some(level) = style.fibonacci_levels.get_mut(*index) {
                    level.visible = !level.visible;
                }
            }),
            DrawingMessage::SetFixedRangeVolumeProfile(config) => {
                self.modify_selected_style(|style| {
                    style.fixed_range_volume_profile = sanitize_volume_profile_config(*config)
                })
            }
            DrawingMessage::ToggleDrawingVisibility(id) => {
                if let Some(drawing) = self
                    .drawings
                    .drawings
                    .iter_mut()
                    .find(|drawing| drawing.id == *id)
                {
                    drawing.visible = !drawing.visible;
                }
            }
            DrawingMessage::FocusDrawing(id) => self.focus_drawing(*id),
            DrawingMessage::ToggleDrawingList => {
                self.drawings.drawing_list_open =
                    !self.drawings.drawings.is_empty() && !self.drawings.drawing_list_open;
            }
            DrawingMessage::DrawingListDragStarted(_) => {
                self.drawings.dragging_drawing_list = true;
                self.drawings.drag_grab_offset = None;
            }
            DrawingMessage::DrawingListDragged(_) => {}
            DrawingMessage::DrawingListDragEnded => self.stop_dragging_drawing_list(),
            DrawingMessage::FloatingPanelDragged(position) => {
                self.drag_drawing_list(*position);
            }
            DrawingMessage::FloatingPanelDragEnded => self.stop_dragging_drawing_list(),
        }
        self.chart.cache.clear_all();
        self.drawings.clear_cache();
        if self.has_fixed_volume_profiles() {
            self.last_tick = std::time::Instant::now() - std::time::Duration::from_secs(1);
        }
        true
    }

    fn drag_drawing_list(&mut self, pointer: Point) {
        if !self.drawings.dragging_drawing_list {
            return;
        }
        let Some(last_pointer) = self.drawings.drag_grab_offset else {
            self.drawings.drag_grab_offset = Some(pointer);
            return;
        };
        let delta = pointer - last_pointer;
        self.drawings.drag_grab_offset = Some(pointer);
        let (width, height) = self.drawing_list_size();
        let max_x = (self.chart.bounds.width - width).max(0.0);
        let max_y = (self.chart.bounds.height - height).max(0.0);
        self.drawings.drawing_list_position.x =
            (self.drawings.drawing_list_position.x + delta.x).clamp(0.0, max_x);
        self.drawings.drawing_list_position.y =
            (self.drawings.drawing_list_position.y + delta.y).clamp(0.0, max_y);
    }

    fn drawing_list_screen_position(&self) -> Point {
        let (width, height) = self.drawing_list_size();
        Point::new(
            self.drawings
                .drawing_list_position
                .x
                .clamp(0.0, (self.chart.bounds.width - width).max(0.0)),
            self.drawings
                .drawing_list_position
                .y
                .clamp(0.0, (self.chart.bounds.height - height).max(0.0)),
        )
    }

    fn drawing_list_size(&self) -> (f32, f32) {
        (
            288.0,
            36.0 + (self.drawings.drawings.len() as f32 * 30.0).clamp(30.0, 240.0),
        )
    }

    fn stop_dragging_drawing_list(&mut self) {
        self.drawings.dragging_drawing_list = false;
        self.drawings.drag_grab_offset = None;
    }

    fn focus_drawing(&mut self, id: u64) {
        let Some(drawing) = self
            .drawings
            .drawings
            .iter()
            .find(|drawing| drawing.id == id)
        else {
            return;
        };
        if let DrawingGeometry::HorizontalLine { price } = drawing.geometry {
            self.chart.translation.y = -self.chart.price_to_y(price);
            self.drawings.selected = Some(id);
            self.drawings.active_tool = DrawingTool::Select;
            return;
        }
        if let DrawingGeometry::VerticalLine { x } = drawing.geometry {
            let x = match x {
                DrawingX::Time(value) => self.chart.interval_to_x(value.as_u64()),
                DrawingX::Tick(value) => self.chart.interval_to_x(value),
            };
            self.chart.translation.x = -x;
            self.drawings.selected = Some(id);
            self.drawings.active_tool = DrawingTool::Select;
            return;
        }
        if let DrawingGeometry::FixedRangeVolumeProfile { first, second } = drawing.geometry {
            let midpoint = UnixMs::new((first.as_u64() + second.as_u64()) / 2);
            self.chart.translation.x = -self.chart.interval_to_x(midpoint.as_u64());
            self.drawings.selected = Some(id);
            self.drawings.active_tool = DrawingTool::Select;
            return;
        }
        let Some(anchor) = drawing_focus_anchor(&drawing.geometry) else {
            return;
        };
        let x = match anchor.x {
            DrawingX::Time(value) => self.chart.interval_to_x(value.as_u64()),
            DrawingX::Tick(value) => self.chart.interval_to_x(value),
        };
        self.chart.translation = Vector::new(-x, -self.chart.price_to_y(anchor.price));
        self.drawings.selected = Some(id);
        self.drawings.active_tool = DrawingTool::Select;
    }

    fn modify_selected_style(&mut self, apply: impl FnOnce(&mut DrawingStyle)) {
        if let Some(id) = self.drawings.selected
            && let Some(index) = self
                .drawings
                .drawings
                .iter()
                .position(|drawing| drawing.id == id)
        {
            let drawing = &mut self.drawings.drawings[index];
            apply(&mut drawing.style);
            let tool = geometry_tool(&drawing.geometry);
            let style = drawing.style.clone();
            if let Some((_, default_style)) = self
                .drawings
                .tool_styles
                .iter_mut()
                .find(|(candidate, _)| *candidate == tool)
            {
                *default_style = style;
            }
        }
    }

    pub(super) fn drawing_canvas_update(
        &self,
        state: &mut CanvasState,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let local = cursor.position_in(bounds);
        match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let point = local?;
                let anchor = self.drawing_anchor(point, bounds);
                if self.drawings.active_tool != DrawingTool::Select {
                    return Some(
                        canvas::Action::publish(Message::Drawing(DrawingMessage::PointerPressed(
                            anchor, point,
                        )))
                        .and_capture(),
                    );
                }
                if let Some(id) = self.drawing_hit_test(point, bounds) {
                    let click = cursor.position().map(|global| {
                        Click::new(global, mouse::Button::Left, state.previous_click)
                    });
                    let is_double = click
                        .as_ref()
                        .is_some_and(|click| click.kind() == click::Kind::Double)
                        && state.previous_hit == Some(id);
                    state.previous_click = click;
                    state.previous_hit = Some(id);
                    let message = if is_double {
                        DrawingMessage::DoubleClicked(id)
                    } else if self.drawings.selected == Some(id)
                        && let Some(handle) = self.drawing_handle_hit(id, point, bounds)
                    {
                        DrawingMessage::ResizeStarted(anchor, point, handle)
                    } else if self.drawings.selected == Some(id) {
                        DrawingMessage::MoveStarted(anchor)
                    } else {
                        // The first click belongs to chart navigation; a double-click selects.
                        return super::super::canvas_interaction(
                            self,
                            &mut state.navigation,
                            event,
                            bounds,
                            cursor,
                        );
                    };
                    return Some(canvas::Action::publish(Message::Drawing(message)).and_capture());
                }
                state.previous_click = None;
                state.previous_hit = None;
                if self.drawings.selected.is_some() {
                    return Some(
                        canvas::Action::publish(Message::Drawing(DrawingMessage::CancelOrCommit))
                            .and_capture(),
                    );
                }
                super::super::canvas_interaction(self, &mut state.navigation, event, bounds, cursor)
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if matches!(
                    self.drawings.draft,
                    Some(Draft::TwoPoint { .. })
                        | Some(Draft::Freehand { .. })
                        | Some(Draft::Moving { .. })
                        | Some(Draft::Resizing { .. })
                ) && let Some(point) = local
                {
                    return Some(
                        canvas::Action::publish(Message::Drawing(DrawingMessage::PointerMoved(
                            self.drawing_anchor(point, bounds),
                            point,
                        )))
                        .and_capture(),
                    );
                }
                super::super::canvas_interaction(self, &mut state.navigation, event, bounds, cursor)
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                match &self.drawings.draft {
                    Some(Draft::Freehand { .. }) => {
                        if let Some(point) = local {
                            return Some(
                                canvas::Action::publish(Message::Drawing(
                                    DrawingMessage::PointerReleased(
                                        self.drawing_anchor(point, bounds),
                                    ),
                                ))
                                .and_capture(),
                            );
                        }
                        return Some(canvas::Action::capture());
                    }
                    Some(Draft::Moving { .. }) | Some(Draft::Resizing { .. }) => {
                        return Some(
                            canvas::Action::publish(Message::Drawing(DrawingMessage::MoveFinished))
                                .and_capture(),
                        );
                    }
                    Some(Draft::TwoPoint { .. }) | Some(Draft::Text { .. }) => {
                        return Some(canvas::Action::capture());
                    }
                    None => {}
                }
                super::super::canvas_interaction(self, &mut state.navigation, event, bounds, cursor)
            }
            canvas::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, .. })
                if matches!(
                    key.as_ref(),
                    iced::keyboard::Key::Named(
                        iced::keyboard::key::Named::Escape | iced::keyboard::key::Named::Enter
                    )
                ) =>
            {
                Some(
                    canvas::Action::publish(Message::Drawing(DrawingMessage::CancelOrCommit))
                        .and_capture(),
                )
            }
            canvas::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, .. })
                if matches!(
                    key.as_ref(),
                    iced::keyboard::Key::Named(iced::keyboard::key::Named::Delete)
                ) =>
            {
                Some(
                    canvas::Action::publish(Message::Drawing(DrawingMessage::DeleteSelected))
                        .and_capture(),
                )
            }
            _ => {
                super::super::canvas_interaction(self, &mut state.navigation, event, bounds, cursor)
            }
        }
    }

    pub fn drawings(&self) -> Vec<Drawing> {
        self.drawings.drawings.clone()
    }
    pub fn set_drawings(&mut self, drawings: Vec<Drawing>) {
        self.drawings.next_id = drawings
            .iter()
            .map(|drawing| drawing.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        self.drawings.drawings = drawings;
        self.drawings.selected = None;
        self.drawings.draft = None;
        self.drawings.clear_cache();
    }
    pub fn set_favorite_drawing_tools(&mut self, favorites: &[DrawingTool]) {
        self.drawings.favorite_tools = sanitize_favorite_drawing_tools(favorites.to_vec());
    }

    pub fn favorite_drawing_tools(&self) -> &[DrawingTool] {
        &self.drawings.favorite_tools
    }

    pub fn drawing_text_input_id(&self) -> Option<iced::widget::Id> {
        matches!(self.drawings.draft, Some(Draft::Text { .. }))
            .then(|| self.drawings.text_input_id.clone())
    }
}

fn geometry_tool(geometry: &DrawingGeometry) -> DrawingTool {
    match geometry {
        DrawingGeometry::Freehand { .. } => DrawingTool::Pen,
        DrawingGeometry::HorizontalLine { .. } => DrawingTool::HorizontalLine,
        DrawingGeometry::VerticalLine { .. } => DrawingTool::VerticalLine,
        DrawingGeometry::Rectangle { .. } => DrawingTool::Rectangle,
        DrawingGeometry::Fibonacci { .. } => DrawingTool::Fibonacci,
        DrawingGeometry::TrendLine { .. } => DrawingTool::TrendLine,
        DrawingGeometry::Text { .. } => DrawingTool::Text,
        DrawingGeometry::FixedRangeVolumeProfile { .. } => DrawingTool::FixedRangeVolumeProfile,
    }
}

fn drawing_focus_anchor(geometry: &DrawingGeometry) -> Option<DrawingAnchor> {
    match geometry {
        DrawingGeometry::HorizontalLine { price } => Some(DrawingAnchor {
            x: DrawingX::Tick(0),
            price: *price,
        }),
        DrawingGeometry::VerticalLine { x } => Some(DrawingAnchor {
            x: *x,
            price: Price::from_units(0),
        }),
        DrawingGeometry::TrendLine { first, second }
        | DrawingGeometry::Rectangle { first, second }
        | DrawingGeometry::Fibonacci { first, second } => Some(DrawingAnchor {
            x: midpoint_x(first.x, second.x),
            price: Price::from_units((first.price.units + second.price.units) / 2),
        }),
        DrawingGeometry::Freehand { points } => points.first().copied(),
        DrawingGeometry::Text { anchor, .. } => Some(*anchor),
        DrawingGeometry::FixedRangeVolumeProfile { first, second } => Some(DrawingAnchor {
            x: DrawingX::Time(UnixMs::new((first.as_u64() + second.as_u64()) / 2)),
            price: Price::from_units(0),
        }),
    }
}

fn midpoint_x(first: DrawingX, second: DrawingX) -> DrawingX {
    match (first, second) {
        (DrawingX::Time(first), DrawingX::Time(second)) => {
            DrawingX::Time(UnixMs::new((first.as_u64() + second.as_u64()) / 2))
        }
        (DrawingX::Tick(first), DrawingX::Tick(second)) => DrawingX::Tick((first + second) / 2),
        (first, _) => first,
    }
}

/// Parses prices pasted from common market formats. A single separator followed
/// by three digits is treated as a thousands separator, so both `63,000` and
/// `63.000` mean 63000. The final separator is otherwise the decimal mark.
fn parse_horizontal_line_price(input: &str) -> Option<f64> {
    let compact = input
        .trim()
        .chars()
        .filter(|character| !matches!(character, ' ' | '\u{a0}' | '_' | '\''))
        .collect::<String>();
    let (negative, body) = if let Some(value) = compact.strip_prefix('-') {
        (true, value)
    } else if let Some(value) = compact.strip_prefix('+') {
        (false, value)
    } else {
        (false, compact.as_str())
    };
    if body.is_empty()
        || body
            .chars()
            .any(|character| !character.is_ascii_digit() && character != '.' && character != ',')
    {
        return None;
    }

    let separators = body
        .char_indices()
        .filter(|(_, character)| matches!(character, '.' | ','))
        .collect::<Vec<_>>();
    let decimal_position = separators.last().and_then(|(position, _)| {
        let decimals = body[position + 1..]
            .chars()
            .take_while(|character| character.is_ascii_digit())
            .count();
        if decimals == 0 {
            return None;
        }
        let has_both_separator_kinds = separators.iter().any(|(_, character)| *character == '.')
            && separators.iter().any(|(_, character)| *character == ',');
        if has_both_separator_kinds || decimals != 3 {
            Some(*position)
        } else {
            None
        }
    });

    if !separators.is_empty() && decimal_position.is_none() {
        let groups = body.split(['.', ',']).collect::<Vec<_>>();
        if groups.iter().any(|group| group.is_empty())
            || groups.iter().skip(1).any(|group| group.len() != 3)
        {
            return None;
        }
    }

    let mut normalized = String::with_capacity(body.len() + usize::from(negative));
    if negative {
        normalized.push('-');
    }
    for (position, character) in body.char_indices() {
        if character.is_ascii_digit() {
            normalized.push(character);
        } else if Some(position) == decimal_position {
            normalized.push('.');
        }
    }
    normalized
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::{Point, Rectangle, Size};

    fn test_chart(kind: data::chart::KlineChartKind) -> KlineChart {
        let ticker_info = exchange::TickerInfo::new(
            exchange::Ticker::new("BTCUSDT", exchange::adapter::Exchange::BinanceLinear),
            0.1,
            0.001,
            None,
        );
        KlineChart::new(
            data::chart::ViewConfig::default(),
            Basis::Time(exchange::Timeframe::M5),
            exchange::unit::PriceStep::from(ticker_info.min_ticksize),
            &[],
            vec![],
            &[],
            ticker_info,
            &kind,
            None,
        )
    }

    #[test]
    fn drawing_center_uses_canvas_local_coordinates() {
        let bounds = Rectangle::new(Point::new(240.0, 90.0), Size::new(800.0, 500.0));

        assert_eq!(drawing_canvas_center(bounds), Point::new(400.0, 250.0));
    }

    #[test]
    fn horizontal_line_price_parser_accepts_grouped_separators() {
        for input in ["63,000", "63.000"] {
            assert_eq!(parse_horizontal_line_price(input), Some(63_000.0));
        }
        for input in ["63,000.5", "63.000,5"] {
            assert_eq!(parse_horizontal_line_price(input), Some(63_000.5));
        }
    }

    #[test]
    fn drawing_toolbar_width_stays_compact() {
        assert_eq!(DRAWING_TOOLBAR_WIDTH, 36.0);
        assert!((32.0..=40.0).contains(&DRAWING_TOOLBAR_WIDTH));
    }

    #[test]
    fn left_rail_is_only_available_on_candlestick_charts() {
        let candles = test_chart(data::chart::KlineChartKind::Candles);
        assert!(candles.left_rail().is_some());

        let footprint = test_chart(data::chart::KlineChartKind::Footprint {
            clusters: data::chart::kline::ClusterKind::default(),
            scaling: data::chart::kline::ClusterScaling::default(),
            studies: vec![],
        });
        assert!(footprint.left_rail().is_none());
    }

    #[test]
    fn selecting_every_drawing_tool_updates_active_tool() {
        let mut chart = test_chart(data::chart::KlineChartKind::Candles);
        for tool in [
            DrawingTool::Select,
            DrawingTool::Pen,
            DrawingTool::HorizontalLine,
            DrawingTool::VerticalLine,
            DrawingTool::Rectangle,
            DrawingTool::Fibonacci,
            DrawingTool::TrendLine,
            DrawingTool::Text,
            DrawingTool::FixedRangeVolumeProfile,
        ] {
            assert!(chart.handle_drawing(&DrawingMessage::ToolSelected(tool)));
            assert_eq!(chart.drawings.active_tool, tool);
        }
    }

    #[test]
    fn drawing_json_round_trip_and_legacy_defaults_are_compatible() {
        let drawing = Drawing {
            id: 7,
            geometry: DrawingGeometry::Rectangle {
                first: DrawingAnchor {
                    x: DrawingX::Tick(10),
                    price: Price::from_f64(100.0),
                },
                second: DrawingAnchor {
                    x: DrawingX::Tick(20),
                    price: Price::from_f64(105.0),
                },
            },
            style: DrawingStyle::default(),
            visible: true,
        };
        let restored: Drawing =
            serde_json::from_str(&serde_json::to_string(&drawing).unwrap()).unwrap();
        assert_eq!(restored, drawing);

        let mut legacy = serde_json::to_value(&drawing).unwrap();
        let legacy_object = legacy.as_object_mut().unwrap();
        legacy_object.remove("style");
        legacy_object.remove("visible");
        let legacy_drawing: Drawing = serde_json::from_value(legacy).unwrap();
        assert_eq!(legacy_drawing.id, drawing.id);
        assert_eq!(legacy_drawing.geometry, drawing.geometry);
        assert_eq!(legacy_drawing.style, DrawingStyle::default());
        assert!(legacy_drawing.visible);

        let mut legacy_style = serde_json::to_value(&drawing.style).unwrap();
        let style_object = legacy_style.as_object_mut().unwrap();
        style_object.remove("text_scale");
        style_object.remove("fibonacci_levels");
        style_object.remove("fixed_range_volume_profile");
        let restored_style: DrawingStyle = serde_json::from_value(legacy_style).unwrap();
        assert_eq!(restored_style, DrawingStyle::default());
    }

    #[test]
    fn category_menu_toggle_and_close_preserve_active_tool() {
        let mut chart = test_chart(data::chart::KlineChartKind::Candles);
        assert!(chart.handle_drawing(&DrawingMessage::ToolSelected(DrawingTool::Rectangle)));
        assert_eq!(chart.drawings.active_tool, DrawingTool::Rectangle);

        assert!(chart.handle_drawing(&DrawingMessage::ToggleCategoryMenu(
            DrawingToolCategory::Annotations
        )));
        assert_eq!(
            chart.drawings.open_category_menu,
            Some(DrawingToolCategory::Annotations)
        );
        assert_eq!(chart.drawings.active_tool, DrawingTool::Rectangle);

        assert!(chart.handle_drawing(&DrawingMessage::ToggleCategoryMenu(
            DrawingToolCategory::Annotations
        )));
        assert_eq!(chart.drawings.open_category_menu, None);
        assert_eq!(chart.drawings.active_tool, DrawingTool::Rectangle);

        assert!(chart.handle_drawing(&DrawingMessage::ToggleCategoryMenu(
            DrawingToolCategory::LinesAndLevels
        )));
        assert!(chart.handle_drawing(&DrawingMessage::CloseCategoryMenu));
        assert_eq!(chart.drawings.open_category_menu, None);
        assert_eq!(chart.drawings.active_tool, DrawingTool::Rectangle);
    }

    #[test]
    fn selecting_tool_from_category_updates_active_recent_and_closes_menu() {
        let mut chart = test_chart(data::chart::KlineChartKind::Candles);
        assert_eq!(
            chart.category_recent_tool(DrawingToolCategory::LinesAndLevels),
            DrawingToolCategory::LinesAndLevels.default_tool()
        );
        assert!(chart.handle_drawing(&DrawingMessage::ToggleCategoryMenu(
            DrawingToolCategory::LinesAndLevels
        )));
        assert!(chart.handle_drawing(&DrawingMessage::ToolSelected(DrawingTool::VerticalLine)));
        assert_eq!(chart.drawings.active_tool, DrawingTool::VerticalLine);
        assert_eq!(
            chart.category_recent_tool(DrawingToolCategory::LinesAndLevels),
            DrawingTool::VerticalLine
        );
        assert_eq!(chart.drawings.open_category_menu, None);

        assert!(chart.handle_drawing(&DrawingMessage::ToggleCategoryMenu(
            DrawingToolCategory::LinesAndLevels
        )));
        assert!(chart.handle_drawing(&DrawingMessage::ToolSelected(DrawingTool::HorizontalLine)));
        assert_eq!(chart.drawings.active_tool, DrawingTool::HorizontalLine);
        assert_eq!(
            chart.category_recent_tool(DrawingToolCategory::LinesAndLevels),
            DrawingTool::HorizontalLine
        );
        assert_eq!(chart.drawings.open_category_menu, None);
    }

    #[test]
    fn favorite_tool_toggles_pin_unpin_without_duplicates_or_state_changes() {
        let mut chart = test_chart(data::chart::KlineChartKind::Candles);
        chart.set_favorite_drawing_tools(&[
            DrawingTool::Pen,
            DrawingTool::Pen,
            DrawingTool::Select,
            DrawingTool::Rectangle,
        ]);
        assert_eq!(
            chart.favorite_drawing_tools().to_vec(),
            vec![DrawingTool::Pen, DrawingTool::Rectangle]
        );
        assert!(chart.handle_drawing(&DrawingMessage::ToolSelected(DrawingTool::Pen)));
        assert!(chart.handle_drawing(&DrawingMessage::ToggleCategoryMenu(
            DrawingToolCategory::Annotations
        )));
        assert!(chart.handle_drawing(&DrawingMessage::ToggleFavoriteTool(DrawingTool::Select)));
        assert!(
            !chart
                .favorite_drawing_tools()
                .contains(&DrawingTool::Select)
        );
        assert!(chart.handle_drawing(&DrawingMessage::ToggleFavoriteTool(DrawingTool::Pen)));
        assert_eq!(
            chart.favorite_drawing_tools().to_vec(),
            vec![DrawingTool::Rectangle]
        );
        assert!(chart.handle_drawing(&DrawingMessage::ToggleFavoriteTool(DrawingTool::Rectangle)));
        assert!(chart.favorite_drawing_tools().is_empty());
        assert!(chart.handle_drawing(&DrawingMessage::ToggleFavoriteTool(DrawingTool::Text)));
        assert_eq!(
            chart.favorite_drawing_tools().to_vec(),
            vec![DrawingTool::Text]
        );
        assert!(chart.handle_drawing(&DrawingMessage::ToggleFavoriteTool(DrawingTool::Text)));
        assert!(chart.favorite_drawing_tools().is_empty());
        assert_eq!(
            chart.drawings.open_category_menu,
            Some(DrawingToolCategory::Annotations)
        );
        assert_eq!(chart.drawings.active_tool, DrawingTool::Pen);
    }

    #[test]
    fn cancel_or_commit_closes_category_menu_and_preserves_active_tool() {
        let mut chart = test_chart(data::chart::KlineChartKind::Candles);
        assert!(chart.handle_drawing(&DrawingMessage::ToolSelected(DrawingTool::TrendLine)));
        assert!(chart.handle_drawing(&DrawingMessage::ToggleCategoryMenu(
            DrawingToolCategory::ShapesAndRetracements
        )));
        assert_eq!(
            chart.drawings.open_category_menu,
            Some(DrawingToolCategory::ShapesAndRetracements)
        );
        assert!(chart.handle_drawing(&DrawingMessage::CancelOrCommit));
        assert_eq!(chart.drawings.open_category_menu, None);
        assert_eq!(chart.drawings.active_tool, DrawingTool::TrendLine);
    }

    #[test]
    fn rail_control_disclosure_arrow_only_marks_categories() {
        for category in DrawingToolCategory::ALL {
            assert!(
                DrawingRailControlKind::Category(category).shows_disclosure_arrow(),
                "{category:?} must show a disclosure arrow"
            );
        }
        for tool in [
            DrawingTool::Pen,
            DrawingTool::HorizontalLine,
            DrawingTool::VerticalLine,
            DrawingTool::Rectangle,
            DrawingTool::Fibonacci,
            DrawingTool::TrendLine,
            DrawingTool::Text,
            DrawingTool::FixedRangeVolumeProfile,
        ] {
            assert!(!DrawingRailControlKind::PinnedFavorite(tool).shows_disclosure_arrow());
        }
        assert!(!DrawingRailControlKind::Select.shows_disclosure_arrow());
        assert!(!DrawingRailControlKind::DrawingsList.shows_disclosure_arrow());
        assert!(!DrawingRailControlKind::ToggleVisibility.shows_disclosure_arrow());
        assert!(!DrawingRailControlKind::ClearAll.shows_disclosure_arrow());
    }

    #[test]
    fn category_tooltips_distinguish_categories_from_tool_actions() {
        for category in DrawingToolCategory::ALL {
            assert_eq!(
                category_tooltip_label(category),
                format!("{} (tools)", category.label())
            );
            assert_ne!(category_tooltip_label(category), category.label());
            for tool in category.tools() {
                assert_ne!(category_tooltip_label(category), tool_tooltip_label(*tool));
            }
        }
        assert_eq!(
            category_tooltip_label(DrawingToolCategory::LinesAndLevels),
            "Lines & Levels (tools)"
        );
        assert_eq!(tool_tooltip_label(DrawingTool::Select), "Select (Esc)");
        assert_eq!(
            tool_tooltip_label(DrawingTool::HorizontalLine),
            "Horizontal Line"
        );
    }

    #[test]
    fn rail_tooltip_suppression_tracks_any_open_category_menu() {
        assert!(!rail_tooltips_suppressed(None));
        for category in DrawingToolCategory::ALL {
            assert!(rail_tooltips_suppressed(Some(category)));
        }
    }

    #[test]
    fn category_disclosure_chevron_follows_theme_tokens() {
        let mut themes = data::config::theme::predefined_themes();
        themes.push(Theme::Custom(data::config::theme::default_theme().into()));
        themes.push(Theme::Custom(
            data::config::theme::legacy_flowsurface_theme().into(),
        ));
        themes.push(Theme::Light);
        themes.push(Theme::Dark);
        themes.push(Theme::TokyoNight);

        for theme in &themes {
            let tokens = crate::style::UiTokens::from_theme(theme);
            assert_eq!(
                category_chevron_color(theme, false, false, false),
                tokens.text_secondary
            );
            assert_eq!(
                category_chevron_color(theme, true, false, false),
                tokens.text_primary
            );
            assert_eq!(
                category_chevron_color(theme, false, false, true),
                tokens.accent
            );
            assert_eq!(
                category_chevron_color(theme, false, true, false),
                tokens.accent
            );
        }
    }

    #[test]
    fn category_menu_switching_escape_and_favorites_stay_chevron_free() {
        let mut chart = test_chart(data::chart::KlineChartKind::Candles);
        assert!(chart.handle_drawing(&DrawingMessage::ToolSelected(DrawingTool::Fibonacci)));
        assert_eq!(chart.drawings.active_tool, DrawingTool::Fibonacci);

        assert!(chart.handle_drawing(&DrawingMessage::ToggleCategoryMenu(
            DrawingToolCategory::LinesAndLevels
        )));
        assert_eq!(
            chart.drawings.open_category_menu,
            Some(DrawingToolCategory::LinesAndLevels)
        );
        assert!(chart.handle_drawing(&DrawingMessage::ToggleCategoryMenu(
            DrawingToolCategory::ShapesAndRetracements
        )));
        assert_eq!(
            chart.drawings.open_category_menu,
            Some(DrawingToolCategory::ShapesAndRetracements)
        );
        assert_eq!(chart.drawings.active_tool, DrawingTool::Fibonacci);

        assert!(chart.handle_drawing(&DrawingMessage::CancelOrCommit));
        assert_eq!(chart.drawings.open_category_menu, None);
        assert_eq!(chart.drawings.active_tool, DrawingTool::Fibonacci);

        chart.set_favorite_drawing_tools(&[
            DrawingTool::Text,
            DrawingTool::Text,
            DrawingTool::Select,
            DrawingTool::Pen,
        ]);
        assert_eq!(
            chart.favorite_drawing_tools().to_vec(),
            vec![DrawingTool::Text, DrawingTool::Pen]
        );
        for tool in chart.favorite_drawing_tools() {
            assert!(!DrawingRailControlKind::PinnedFavorite(*tool).shows_disclosure_arrow());
        }
        assert!(chart.handle_drawing(&DrawingMessage::ToggleFavoriteTool(DrawingTool::Text)));
        assert_eq!(
            chart.favorite_drawing_tools().to_vec(),
            vec![DrawingTool::Pen]
        );
        assert!(chart.handle_drawing(&DrawingMessage::ToggleFavoriteTool(DrawingTool::Pen)));
        assert!(chart.favorite_drawing_tools().is_empty());
    }
}
