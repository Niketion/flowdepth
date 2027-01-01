use crate::chart::ticks::{AxisLabel, x};
use crate::style;
use crate::widget::chart::SeriesLike;
use crate::widget::chart::Zoom;
use crate::widget::chart::domain;

use data::UserTimezone;
use data::chart::ticks::{Y_LABEL_DENSITY, x_labels_that_fit, y_labels_that_fit};
use exchange::{TickerInfo, Timeframe, UnixMs};

use iced::advanced::widget::tree::{self, Tree};
use iced::advanced::{self, Layout, Shell, Widget, layout, renderer};
use iced::theme::Palette;
use iced::widget::canvas;
use iced::{
    Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector, mouse, window,
};
use iced_core::renderer::Quad;

use chrono::TimeZone;

const Y_AXIS_GUTTER: f32 = 66.0; // px
const X_AXIS_HEIGHT: f32 = 24.0;

const TEXT_SIZE: f32 = style::text_size::BODY;

const ZOOM_STEP_PCT: f32 = 0.05; // 5% per scroll "line"

/// Gap breaker to avoid drawing across missing data
const GAP_BREAK_MULTIPLIER: f32 = 3.0;

pub const DEFAULT_ZOOM_POINTS: usize = 150;
pub const MIN_ZOOM_POINTS: usize = 2;
pub const MAX_ZOOM_POINTS: usize = 5000;

const LEGEND_TEXT_SIZE: f32 = style::text_size::META;
const LEGEND_CHAR_W: f32 = LEGEND_TEXT_SIZE * 0.62;
const LEGEND_PADDING: f32 = 4.0;
const LEGEND_HEIGHT: f32 = 20.0;
const LEGEND_BAND_HEIGHT: f32 = 24.0;
const LEGEND_MARGIN: f32 = 4.0;
const LEGEND_ITEM_GAP: f32 = 12.0;
const LEGEND_SWATCH_W: f32 = 8.0;
const LEGEND_SWATCH_GAP: f32 = 4.0;
const LEGEND_VALUE_GAP: f32 = 4.0;
const LEGEND_BORDER_W: f32 = 1.0;
const LEGEND_MIN_W: f32 = 40.0;
const END_PILL_HEIGHT: f32 = 15.0;
const END_PILL_INSET: f32 = 2.0;

const ZERO_BASELINE_LABEL: &str = "0.00%";

#[derive(Debug, Clone)]
pub enum LineComparisonEvent {
    ZoomChanged(Zoom),
    PanChanged(f32),
    SeriesCog(TickerInfo),
    SeriesRemove(TickerInfo),
    XAxisDoubleClick,
}

struct State {
    plot_cache: canvas::Cache,
    y_axis_cache: canvas::Cache,
    x_axis_cache: canvas::Cache,
    overlay_cache: canvas::Cache,
    is_panning: bool,
    last_cursor: Option<Point>,
    last_cache_rev: u64,
    // Track previous click for double-click detection
    previous_click: Option<iced_core::mouse::Click>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            plot_cache: canvas::Cache::new(),
            y_axis_cache: canvas::Cache::new(),
            x_axis_cache: canvas::Cache::new(),
            overlay_cache: canvas::Cache::new(),
            is_panning: false,
            last_cursor: None,
            last_cache_rev: 0,
            previous_click: None,
        }
    }
}

impl State {
    fn clear_all_caches(&mut self) {
        self.plot_cache.clear();
        self.y_axis_cache.clear();
        self.x_axis_cache.clear();
        self.overlay_cache.clear();
    }
}

pub struct LineComparison<'a, S> {
    series: &'a [S],
    stroke_width: f32,
    zoom: Zoom,
    pan: f32,
    timeframe: Timeframe,
    timezone: UserTimezone,
    version: u64,
}

impl<'a, S> LineComparison<'a, S>
where
    S: SeriesLike,
{
    pub fn new(series: &'a [S], timeframe: Timeframe) -> Self {
        Self {
            series,
            stroke_width: 2.0,
            zoom: Zoom::points(DEFAULT_ZOOM_POINTS),
            timeframe,
            pan: 0.0,
            timezone: UserTimezone::Utc,
            version: 0,
        }
    }

    pub fn with_zoom(mut self, zoom: Zoom) -> Self {
        self.zoom = zoom;
        self
    }

    pub fn with_pan(mut self, pan: f32) -> Self {
        self.pan = pan;
        self
    }

    pub fn with_timezone(mut self, tz: UserTimezone) -> Self {
        self.timezone = tz;
        self
    }

    pub fn version(mut self, rev: u64) -> Self {
        self.version = rev;
        self
    }

    fn max_points_available(&self) -> usize {
        self.series
            .iter()
            .map(|s| s.points().len())
            .max()
            .unwrap_or(0)
    }

    fn normalize_zoom(&self, z: Zoom) -> Zoom {
        if z.is_all() {
            return Zoom::all();
        }
        let n = z.0.clamp(MIN_ZOOM_POINTS, MAX_ZOOM_POINTS);
        Zoom::points(n)
    }

    fn step_zoom_percent(&self, current: Zoom, zoom_in: bool) -> Zoom {
        let len = self.max_points_available().max(MIN_ZOOM_POINTS);
        let base_n = if current.is_all() {
            len
        } else {
            current.0.clamp(MIN_ZOOM_POINTS, MAX_ZOOM_POINTS)
        };

        let step = ((base_n as f32) * ZOOM_STEP_PCT).ceil().max(1.0) as usize;

        let new_n = if zoom_in {
            base_n.saturating_sub(step).max(MIN_ZOOM_POINTS)
        } else {
            base_n.saturating_add(step).min(MAX_ZOOM_POINTS)
        };

        Zoom::points(new_n)
    }

    fn current_x_span(&self) -> f32 {
        let mut any = false;
        let mut data_min_x = u64::MAX;
        let mut data_max_x = u64::MIN;
        for s in self.series {
            for (x, _) in s.points() {
                any = true;
                if *x < data_min_x {
                    data_min_x = *x;
                }
                if *x > data_max_x {
                    data_max_x = *x;
                }
            }
        }
        if !any {
            return 1.0;
        }
        if self.zoom.is_all() {
            ((data_max_x - data_min_x) as f32).max(1.0)
        } else {
            let n = self.zoom.0.clamp(MIN_ZOOM_POINTS, MAX_ZOOM_POINTS);
            let dt = (self.dt_ms_est() as f32).max(1e-6);
            ((n.saturating_sub(1)) as f32 * dt).max(1.0)
        }
    }

    fn dt_ms_est(&self) -> u64 {
        self.timeframe.to_milliseconds()
    }

    fn compute_domains(&self, pan_points: f32) -> Option<((u64, u64), (f32, f32))> {
        if self.series.is_empty() {
            return None;
        }

        let dt = self.dt_ms_est().max(1);
        let all_points: Vec<&[(u64, f32)]> = self.series.iter().map(|s| s.points()).collect();

        let (min_x, max_x) = domain::window(&all_points, self.zoom, pan_points, dt)?;
        let (min_pct, max_pct) = domain::pct_domain(&all_points, min_x, max_x)?;

        Some(((min_x, max_x), (min_pct, max_pct)))
    }

    fn compute_scene(&self, layout: Layout<'_>, cursor: mouse::Cursor) -> Option<Scene> {
        let ((min_x, max_x), (min_pct, max_pct)) = self.compute_domains(self.pan)?;

        let regions = Regions::from_layout(layout);
        let plot = regions.plot;
        let span_ms = max_x.saturating_sub(min_x).max(1) as f32;
        let px_per_ms = if plot.width > 0.0 {
            plot.width / span_ms
        } else {
            1.0
        };

        let ctx = PlotContext {
            regions,
            min_x,
            max_x,
            min_pct,
            max_pct,
            px_per_ms,
        };

        let total_ticks = y_labels_that_fit(plot.height, TEXT_SIZE, Y_LABEL_DENSITY);
        let (all_ticks, step) = super::ticks(min_pct, max_pct, total_ticks);
        let mut ticks: Vec<f32> = all_ticks
            .into_iter()
            .filter(|t| (*t >= min_pct - f32::EPSILON) && (*t <= max_pct + f32::EPSILON))
            .collect();
        if ticks.is_empty() {
            ticks = vec![min_pct, max_pct];
        }
        let labels: Vec<String> = ticks
            .iter()
            .map(|t| format_signed_pct(*t, step, false))
            .collect();

        let end_labels = self.collect_end_labels(&ctx, step);
        let plot_rect = ctx.plot_rect();

        let cursor_root_local = cursor.position_in(layout.bounds());

        let cursor_info: Option<CursorInfo> = if let Some(local) = cursor_root_local {
            match ctx.regions.hit_test(local) {
                HitZone::Plot => {
                    let cx = local.x.clamp(plot_rect.x, plot_rect.x + plot_rect.width);
                    let ms_from_min = ((cx - plot_rect.x) / ctx.px_per_ms).round() as u64;
                    let x_domain_raw = ctx.min_x.saturating_add(ms_from_min);

                    let dt = self.dt_ms_est().max(1);
                    let lower = domain::align_floor(x_domain_raw, dt);
                    let upper = domain::align_ceil(x_domain_raw, dt);
                    let snapped_x = if x_domain_raw.saturating_sub(lower)
                        <= upper.saturating_sub(x_domain_raw)
                    {
                        lower
                    } else {
                        upper
                    }
                    .clamp(ctx.min_x, ctx.max_x);

                    let t = ((local.y - plot_rect.y) / plot_rect.height).clamp(0.0, 1.0);
                    let pct = ctx.min_pct + (1.0 - t) * (ctx.max_pct - ctx.min_pct);
                    Some(CursorInfo {
                        x_domain: snapped_x,
                        y_pct: pct,
                    })
                }
                _ => None,
            }
        } else {
            None
        };

        let legend_layout = self.compute_legend_layout(&ctx, step);
        let mut reserved_y: Option<Rectangle> = None;
        if let Some(ci) = cursor_info {
            let plot_rect = ctx.plot_rect();

            let t =
                ((ci.y_pct - ctx.min_pct) / (ctx.max_pct - ctx.min_pct).max(1e-6)).clamp(0.0, 1.0);
            let cy_px = plot_rect.y + plot_rect.height - t * plot_rect.height;

            let pct_str = format_signed_pct(ci.y_pct, step, true);
            let pct_est_w = (pct_str.len() as f32) * (TEXT_SIZE * 0.6) + 10.0;

            let gutter_w = ctx.gutter_width();
            let y_w = pct_est_w.clamp(40.0, gutter_w - 8.0);
            let y_h = TEXT_SIZE + 6.0;

            let ylbl_x_right = ctx.regions.y_axis.x + gutter_w - 2.0;
            let ylbl_x = (ylbl_x_right - y_w).max(ctx.regions.y_axis.x + 2.0);
            reserved_y =
                crosshair_badge_center(cy_px, plot_rect.y, plot_rect.height, y_h).map(|y| {
                    Rectangle {
                        x: ylbl_x,
                        y: y - y_h * 0.5,
                        width: y_w,
                        height: y_h,
                    }
                });
        }

        Some(Scene {
            ctx,
            y_ticks: ticks,
            y_labels: labels,
            end_labels,
            cursor: cursor_info,
            reserved_y,
            y_step: step,
            legend: legend_layout,
        })
    }

    fn compute_legend_layout(&self, ctx: &PlotContext, step: f32) -> Option<LegendLayout> {
        if self.series.is_empty() {
            return None;
        }
        let plot_rect = ctx.plot_rect();
        let available_w = (plot_rect.width - LEGEND_MARGIN * 2.0).max(0.0);
        if available_w < LEGEND_MIN_W {
            return None;
        }

        let entries: Vec<(String, String, Color)> = self
            .series
            .iter()
            .map(|series| {
                (
                    legend_series_symbol(series),
                    legend_pct_for_series(series, ctx, step),
                    series.color(),
                )
            })
            .collect();
        let count = entries.len() as f32;
        let fixed_width = LEGEND_PADDING * 2.0
            + (entries.len().saturating_sub(1) as f32) * LEGEND_ITEM_GAP
            + count * (LEGEND_SWATCH_W + LEGEND_SWATCH_GAP + LEGEND_VALUE_GAP);
        let pct_width: f32 = entries
            .iter()
            .map(|(_, pct, _)| pct.chars().count() as f32 * LEGEND_CHAR_W)
            .sum();
        if fixed_width + pct_width > available_w {
            return None;
        }
        let symbol_budget_px = (available_w - fixed_width - pct_width).max(0.0);
        let symbol_chars_per_item =
            (symbol_budget_px / LEGEND_CHAR_W / entries.len() as f32).floor() as usize;

        let mut total_width = fixed_width + pct_width;
        let mut truncated: Vec<(String, String, Color)> = Vec::with_capacity(entries.len());
        for (symbol, pct, color) in entries {
            let symbol = if symbol.chars().count() > symbol_chars_per_item {
                truncate_legend_label(&symbol, symbol_chars_per_item)
            } else {
                symbol
            };
            total_width += symbol.chars().count() as f32 * LEGEND_CHAR_W;
            truncated.push((symbol, pct, color));
        }
        if total_width > available_w + 0.001 {
            return None;
        }

        let bg = Rectangle {
            x: plot_rect.x + LEGEND_MARGIN,
            y: (LEGEND_BAND_HEIGHT - LEGEND_HEIGHT) * 0.5,
            width: total_width.max(LEGEND_MIN_W.min(available_w)),
            height: LEGEND_HEIGHT,
        };
        let y_center = bg.y + bg.height * 0.5;
        let mut x = bg.x + LEGEND_PADDING;
        let mut items = Vec::with_capacity(truncated.len());
        for (symbol, pct, color) in truncated {
            let swatch_center = Point::new(x + LEGEND_SWATCH_W * 0.5, y_center);
            x += LEGEND_SWATCH_W + LEGEND_SWATCH_GAP;
            let symbol_x = x;
            x += symbol.chars().count() as f32 * LEGEND_CHAR_W + LEGEND_VALUE_GAP;
            let pct_x = x;
            x += pct.chars().count() as f32 * LEGEND_CHAR_W + LEGEND_ITEM_GAP;
            items.push(LegendItemLayout {
                swatch_center,
                symbol,
                pct,
                symbol_x,
                pct_x,
                color,
            });
        }

        Some(LegendLayout { bg, items })
    }

    fn collect_end_labels(&self, ctx: &PlotContext, step: f32) -> Vec<EndLabel> {
        let mut end_labels: Vec<EndLabel> = Vec::new();
        let plot = ctx.plot_rect();

        for s in self.series.iter() {
            let Some((y0, y1)) = visible_baseline_and_last(s, ctx) else {
                continue;
            };
            let pct_label = ((y1 / y0) - 1.0) * 100.0;
            let mut py_local = ctx.map_y(pct_label);
            if plot.height >= END_PILL_HEIGHT {
                let half_pill = END_PILL_HEIGHT * 0.5;
                py_local = py_local.clamp(half_pill, plot.height - half_pill);
            } else {
                py_local = plot.height * 0.5;
            }
            let bg_color = s.color();
            let text_color = style::readable_text_on(bg_color, Color::WHITE, 4.5);
            let label_text = format_signed_pct(pct_label, step, true);
            end_labels.push(EndLabel {
                pos: Point::new(ctx.regions.y_axis.x, plot.y + py_local),
                pct_change: label_text,
                bg_color,
                text_color,
            });
        }

        resolve_end_label_positions(&mut end_labels, plot.y, plot.y + plot.height);
        end_labels
    }

    fn format_crosshair_time(ts_ms: u64, tz: UserTimezone) -> String {
        let ts_i64 = ts_ms as i64;
        match tz {
            UserTimezone::Utc => {
                if let Some(dt) = chrono::Utc.timestamp_millis_opt(ts_i64).single() {
                    dt.format("%a %b %-d %H:%M").to_string()
                } else {
                    ts_ms.to_string()
                }
            }
            UserTimezone::Local => {
                if let Some(dt) = chrono::Local.timestamp_millis_opt(ts_i64).single() {
                    dt.format("%a %b %-d %H:%M").to_string()
                } else {
                    ts_ms.to_string()
                }
            }
        }
    }
}

impl<'a, S, M> Widget<M, Theme, Renderer> for LineComparison<'a, S>
where
    S: SeriesLike,
    M: Clone + 'static + From<LineComparisonEvent>,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size {
            width: Length::Fill,
            height: Length::Fill,
        }
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        // Column: [ legend band, Row(plot, y_axis), x_axis ]
        let gutter_w = Y_AXIS_GUTTER;
        let x_axis_h = X_AXIS_HEIGHT;
        let legend_h = LEGEND_BAND_HEIGHT;

        let row_node = layout::next_to_each_other(
            &limits.shrink(Size::new(0.0, x_axis_h + legend_h)),
            0.0,
            |l| {
                layout::atomic(
                    &l.shrink(Size::new(gutter_w, 0.0)),
                    Length::Fill,
                    Length::Fill,
                )
            },
            |l| layout::atomic(l, gutter_w, Length::Fill),
        );
        let legend_node = layout::atomic(limits, Length::Fill, legend_h);
        let x_axis_node = layout::atomic(limits, Length::Fill, x_axis_h);

        let row_node_height = row_node.size().height;
        let total_w = row_node.size().width;
        let total_h = legend_h + row_node_height + x_axis_h;

        layout::Node::with_children(
            Size::new(total_w, total_h),
            vec![
                legend_node.move_to(Point::new(0.0, 0.0)),
                row_node.move_to(Point::new(0.0, legend_h)),
                x_axis_node.move_to(Point::new(0.0, legend_h + row_node_height)),
            ],
        )
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        shell: &mut Shell<'_, M>,
        _viewport: &Rectangle,
    ) {
        if shell.is_event_captured() {
            return;
        }

        match event {
            Event::Mouse(mouse_event) => {
                let state = tree.state.downcast_mut::<State>();
                let bounds = layout.bounds();
                let regions = Regions::from_layout(layout);

                let Some(cursor_pos) = cursor.position_in(bounds) else {
                    if state.is_panning {
                        state.is_panning = false;
                        state.last_cursor = None;
                    }
                    return;
                };

                let zone = regions.hit_test(cursor_pos);

                match mouse_event {
                    mouse::Event::WheelScrolled {
                        delta: mouse::ScrollDelta::Lines { y, .. },
                    } => {
                        if !matches!(zone, HitZone::Plot) {
                            return;
                        }

                        let zoom_in = *y > 0.0;
                        let new_zoom = self.step_zoom_percent(self.zoom, zoom_in);

                        if new_zoom != self.zoom {
                            shell.publish(M::from(LineComparisonEvent::ZoomChanged(
                                self.normalize_zoom(new_zoom),
                            )));
                            state.clear_all_caches();
                        }
                    }
                    mouse::Event::ButtonPressed(mouse::Button::Left) => {
                        if let Some(global_pos) = cursor.position() {
                            let new_click = iced_core::mouse::Click::new(
                                global_pos,
                                mouse::Button::Left,
                                state.previous_click,
                            );

                            if matches!(zone, HitZone::XAxis)
                                && new_click.kind() == iced_core::mouse::click::Kind::Double
                            {
                                shell.publish(M::from(LineComparisonEvent::XAxisDoubleClick));
                                state.clear_all_caches();
                                state.previous_click = Some(new_click);
                                return;
                            }

                            state.previous_click = Some(new_click);
                        } else {
                            state.previous_click = None;
                        }

                        if matches!(zone, HitZone::XAxis) {
                            return;
                        }

                        if matches!(zone, HitZone::Plot) {
                            state.is_panning = true;
                            state.last_cursor = Some(cursor_pos);
                        }
                    }
                    mouse::Event::ButtonReleased(mouse::Button::Left) => {
                        state.is_panning = false;
                        state.last_cursor = None;
                    }
                    mouse::Event::CursorMoved { .. } => {
                        if state.is_panning {
                            let prev = state.last_cursor.unwrap_or(cursor_pos);
                            let dx_px = cursor_pos.x - prev.x;

                            if dx_px.abs() > 0.0 {
                                let x_span = self.current_x_span(); // in milliseconds
                                let plot_w = regions.plot.width.max(1.0);
                                let dx_ms = -(dx_px) * (x_span / plot_w);
                                let dt = self.dt_ms_est().max(1) as f32;
                                let dx_pts = dx_ms / dt;

                                let event = LineComparisonEvent::PanChanged(self.pan + dx_pts);

                                shell.publish(M::from(event));
                                state.clear_all_caches();
                            }
                            state.last_cursor = Some(cursor_pos);
                        } else if matches!(zone, HitZone::Plot) {
                            state.overlay_cache.clear();
                        }
                    }
                    _ => {}
                }
            }
            Event::Window(window::Event::RedrawRequested(_)) => {
                let state = tree.state.downcast_mut::<State>();

                if state.last_cache_rev != self.version {
                    state.clear_all_caches();
                    state.last_cache_rev = self.version;
                }
            }
            _ => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        use advanced::Renderer as _;

        let state = tree.state.downcast_ref::<State>();
        let Some(scene) = self.compute_scene(layout, cursor) else {
            return;
        };

        let bounds = layout.bounds();
        let palette = theme.palette();
        let tokens = style::UiTokens::from_theme(theme);

        renderer.with_translation(Vector::new(bounds.x, bounds.y), |r| {
            let plot_rect = scene.ctx.plot_rect();

            let plot_geom = state.plot_cache.draw(r, plot_rect.size(), |frame| {
                self.fill_main_geometry(
                    frame,
                    &scene.ctx,
                    &scene.y_ticks,
                    &scene.end_labels,
                    &tokens,
                );
            });

            let y_rect = scene.ctx.regions.y_axis;
            let y_geom = state.y_axis_cache.draw(r, y_rect.size(), |frame| {
                self.fill_y_axis_labels(
                    frame,
                    &scene.ctx,
                    &scene.y_ticks,
                    &scene.y_labels,
                    &scene.end_labels,
                    &tokens,
                );
            });

            let x_rect = scene.ctx.regions.x_axis;
            let x_geom = state.x_axis_cache.draw(r, x_rect.size(), |frame| {
                self.fill_x_axis_labels(frame, &scene.ctx, palette, &tokens);
            });

            let overlay_geom = state.overlay_cache.draw(r, bounds.size(), |frame| {
                self.fill_overlay_y_labels(
                    frame,
                    &scene.end_labels,
                    scene.ctx.regions.y_axis.x,
                    scene.ctx.gutter_width(),
                    scene.reserved_y.as_ref(),
                );
                self.fill_top_left_legend(frame, &tokens, scene.legend.as_ref());
                self.fill_crosshair(frame, &scene, &tokens);
            });

            r.with_translation(Vector::new(plot_rect.x, plot_rect.y), |r| {
                use iced::advanced::graphics::geometry::Renderer as _;
                r.draw_geometry(plot_geom);
            });
            r.with_translation(Vector::new(y_rect.x, y_rect.y), |r| {
                use iced::advanced::graphics::geometry::Renderer as _;
                r.draw_geometry(y_geom);
            });
            r.with_translation(Vector::new(x_rect.x, x_rect.y), |r| {
                use iced::advanced::graphics::geometry::Renderer as _;
                r.draw_geometry(x_geom);
            });

            let splitter_color = tokens.border_subtle;
            r.fill_quad(
                Quad {
                    bounds: Rectangle {
                        x: plot_rect.x,
                        y: plot_rect.y + plot_rect.height,
                        width: plot_rect.width + scene.ctx.regions.y_axis.width,
                        height: 1.0,
                    },
                    snap: true,
                    ..Default::default()
                },
                splitter_color,
            );
            r.fill_quad(
                Quad {
                    bounds: Rectangle {
                        x: plot_rect.x + plot_rect.width,
                        y: plot_rect.y,
                        width: 1.0,
                        height: plot_rect.height,
                    },
                    snap: true,
                    ..Default::default()
                },
                splitter_color,
            );

            r.with_layer(
                Rectangle {
                    x: 0.0,
                    y: 0.0,
                    width: bounds.width,
                    height: bounds.height,
                },
                |r| {
                    use iced::advanced::graphics::geometry::Renderer as _;
                    r.draw_geometry(overlay_geom);
                },
            );
        });
    }

    fn mouse_interaction(
        &self,
        _state: &Tree,
        layout: Layout<'_>,
        cursor: advanced::mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> advanced::mouse::Interaction {
        if let Some(cursor_in_layout) = cursor.position_in(layout.bounds()) {
            if let Some(scene) = self.compute_scene(layout, cursor) {
                let state = _state.state.downcast_ref::<State>();
                if state.is_panning {
                    return advanced::mouse::Interaction::Grabbing;
                }

                match scene.ctx.regions.hit_test(cursor_in_layout) {
                    HitZone::Plot => advanced::mouse::Interaction::Crosshair,
                    _ => advanced::mouse::Interaction::default(),
                }
            } else {
                advanced::mouse::Interaction::default()
            }
        } else {
            advanced::mouse::Interaction::default()
        }
    }
}

impl<'a, S> LineComparison<'a, S>
where
    S: SeriesLike,
{
    fn fill_main_geometry(
        &self,
        frame: &mut canvas::Frame,
        ctx: &PlotContext,
        y_ticks: &[f32],
        end_labels: &[EndLabel],
        tokens: &style::UiTokens,
    ) {
        let plot = ctx.plot_rect();
        frame.fill_rectangle(Point::ORIGIN, plot.size(), tokens.panel_bg);

        let grid_color = tokens
            .border_subtle
            .scale_alpha(if tokens.is_dark { 0.7 } else { 0.85 });
        for tick in y_ticks {
            if tick.abs() < f32::EPSILON {
                continue;
            }
            let y = ctx.map_y(*tick);
            if y.is_finite() && y >= 0.0 && y <= plot.height && plot.width > 0.0 {
                let y = y.floor().min((plot.height - 1.0).max(0.0));
                frame.fill_rectangle(Point::new(0.0, y), Size::new(plot.width, 1.0), grid_color);
            }
        }

        if ctx.min_pct <= 0.0 && ctx.max_pct >= 0.0 && plot.width > 0.0 && plot.height > 0.0 {
            let zero_y = ctx.map_y(0.0).round();
            let baseline_color =
                tokens
                    .text_muted
                    .scale_alpha(if tokens.is_dark { 0.65 } else { 0.75 });
            frame.stroke(
                &canvas::Path::line(Point::new(0.0, zero_y), Point::new(plot.width, zero_y)),
                canvas::Stroke {
                    line_dash: canvas::LineDash {
                        segments: &[4.0, 4.0],
                        offset: 0,
                    },
                    ..canvas::Stroke::default()
                        .with_color(baseline_color)
                        .with_width(1.0)
                },
            );
            let zero_tick_visible = y_ticks
                .iter()
                .any(|tick| tick.abs() < 1e-6 && y_tick_visible(*tick, ctx, plot, end_labels));
            if !zero_tick_visible {
                let (label_y, align_y) = if zero_y >= TEXT_SIZE + 4.0 {
                    ((zero_y - 4.0).max(0.0), iced::Alignment::End)
                } else {
                    ((zero_y + 4.0).min(plot.height), iced::Alignment::Start)
                };
                frame.fill_text(canvas::Text {
                    content: ZERO_BASELINE_LABEL.to_owned(),
                    position: Point::new(6.0, label_y),
                    color: tokens.text_muted,
                    size: (TEXT_SIZE - 1.0).into(),
                    font: style::AZERET_MONO,
                    align_x: iced::Alignment::Start.into(),
                    align_y: align_y.into(),
                    ..Default::default()
                });
            }
        }

        for s in self.series.iter() {
            let pts = s.points();
            if pts.is_empty() {
                continue;
            }

            let idx_right = pts.iter().position(|(x, _)| *x >= ctx.min_x);
            let y0 = match idx_right {
                Some(0) => pts[0].1,
                Some(i) => {
                    let (x0, y0_) = pts[i - 1];
                    let (x1, y1_) = pts[i];
                    let dx = (x1.saturating_sub(x0)) as f32;
                    if dx > 0.0 {
                        let t = (ctx.min_x.saturating_sub(x0)) as f32 / dx;
                        y0_ + (y1_ - y0_) * t.clamp(0.0, 1.0)
                    } else {
                        y0_
                    }
                }
                None => continue,
            };

            if y0 == 0.0 {
                continue;
            }

            let mut builder = canvas::path::Builder::new();

            let gap_thresh: u64 = ((self.dt_ms_est() as f32) * GAP_BREAK_MULTIPLIER)
                .max(1.0)
                .round() as u64;

            let mut prev_x: Option<u64>;
            match idx_right {
                Some(ir) if ir > 0 => {
                    let px0 = ctx.map_x(ctx.min_x);
                    let py0 = ctx.map_y(0.0);
                    builder.move_to(Point::new(px0, py0));
                    prev_x = Some(ctx.min_x);
                }
                Some(0) => {
                    let (fx, fy) = pts[0];
                    if fx <= ctx.max_x {
                        let pct = ((fy / y0) - 1.0) * 100.0;
                        builder.move_to(Point::new(ctx.map_x(fx), ctx.map_y(pct)));
                        prev_x = Some(fx);
                    } else {
                        continue;
                    }
                }
                _ => continue,
            }

            let start_idx = idx_right.unwrap_or(pts.len());

            for (x, y) in pts.iter().skip(start_idx) {
                if *x > ctx.max_x {
                    break;
                }
                let pct = ((*y / y0) - 1.0) * 100.0;
                let px = ctx.map_x(*x);
                let py = ctx.map_y(pct);

                let connect = match prev_x {
                    Some(prev) => x.saturating_sub(prev) <= gap_thresh,
                    None => false,
                };

                if connect {
                    builder.line_to(Point::new(px, py));
                } else {
                    builder.move_to(Point::new(px, py));
                }
                prev_x = Some(*x);
            }

            let path = builder.build();
            frame.stroke(
                &path,
                canvas::Stroke::default()
                    .with_color(s.color())
                    .with_width(self.stroke_width),
            );
        }
    }

    fn fill_overlay_y_labels(
        &self,
        frame: &mut canvas::Frame,
        end_labels: &[EndLabel],
        plot_right_x: f32,
        gutter: f32,
        reserved_y: Option<&Rectangle>,
    ) {
        for label in end_labels {
            let rect = end_pill_rect(plot_right_x, gutter, &label.pct_change, label.pos.y);
            let intersects_reserved = reserved_y.map(|res| rect.intersects(res)).unwrap_or(false);
            if intersects_reserved || rect.width <= 0.0 || rect.height <= 0.0 {
                continue;
            }
            frame.fill(
                &canvas::Path::rounded_rectangle(rect.position(), rect.size(), 3.0.into()),
                label.bg_color,
            );
            frame.fill_text(canvas::Text {
                content: label.pct_change.clone(),
                position: Point::new(rect.x + rect.width * 0.5, rect.y + rect.height * 0.5),
                color: label.text_color,
                size: LEGEND_TEXT_SIZE.into(),
                font: style::AZERET_MONO,
                align_x: iced::Alignment::Center.into(),
                align_y: iced::Alignment::Center.into(),
                ..Default::default()
            });
        }
    }

    fn fill_y_axis_labels(
        &self,
        frame: &mut canvas::Frame,
        ctx: &PlotContext,
        ticks: &[f32],
        labels: &[String],
        end_labels: &[EndLabel],
        tokens: &style::UiTokens,
    ) {
        let plot = ctx.plot_rect();
        frame.fill_rectangle(
            Point::ORIGIN,
            Size::new(ctx.gutter_width(), plot.height),
            tokens.panel_bg,
        );
        for (i, tick) in ticks.iter().enumerate() {
            if !y_tick_visible(*tick, ctx, plot, end_labels) {
                continue;
            }
            let half_txt = TEXT_SIZE * 0.5;
            let y_local = ctx
                .map_y(*tick)
                .clamp(half_txt, (plot.height - half_txt).max(half_txt));

            let right_x = ctx.gutter_width() - 4.0;
            frame.fill_text(canvas::Text {
                content: labels[i].clone(),
                position: Point::new(right_x, y_local),
                color: tokens.text_secondary,
                size: TEXT_SIZE.into(),
                font: style::AZERET_MONO,
                align_x: iced::Alignment::End.into(),
                align_y: iced::Alignment::Center.into(),
                ..Default::default()
            });
        }
    }

    fn fill_x_axis_labels(
        &self,
        frame: &mut canvas::Frame,
        ctx: &PlotContext,
        palette: &Palette,
        tokens: &style::UiTokens,
    ) {
        let plot_rect = ctx.plot_rect();
        frame.fill_rectangle(Point::ORIGIN, ctx.regions.x_axis.size(), tokens.panel_bg);
        let labels_can_fit = x_labels_that_fit(plot_rect.width, TEXT_SIZE) as i32;

        let span_ms = (f64::from(plot_rect.width) / f64::from(ctx.px_per_ms)).round() as u64;

        let labels = x::generate_time_labels(
            self.timeframe,
            self.timezone,
            Rectangle {
                x: 0.0,
                y: 0.0,
                width: plot_rect.width,
                height: X_AXIS_HEIGHT,
            },
            UnixMs::new(ctx.min_x),
            UnixMs::new(ctx.max_x),
            span_ms,
            labels_can_fit,
            palette,
        );

        let labels: Vec<AxisLabel> = labels
            .into_iter()
            .filter(|l| {
                let AxisLabel::X { bounds, .. } = l else {
                    return true;
                };
                bounds.x >= 2.0 && bounds.x + bounds.width <= plot_rect.width - 2.0
            })
            .map(|mut label| {
                if let AxisLabel::X { label, .. } = &mut label {
                    label.background_color = None;
                    label.text_color = tokens.text_secondary;
                }
                label
            })
            .collect();

        AxisLabel::filter_and_draw(&labels, frame);
    }

    fn fill_top_left_legend(
        &self,
        frame: &mut canvas::Frame,
        tokens: &style::UiTokens,
        legend_layout: Option<&LegendLayout>,
    ) {
        let Some(layout) = legend_layout else {
            return;
        };
        frame.fill_rectangle(
            layout.bg.position(),
            layout.bg.size(),
            tokens.panel_bg.scale_alpha(0.85),
        );
        fill_rect_outline(frame, layout.bg, tokens.border_subtle, LEGEND_BORDER_W);

        let y_center = layout.bg.y + layout.bg.height * 0.5;
        for item in &layout.items {
            frame.fill(
                &canvas::Path::circle(item.swatch_center, LEGEND_SWATCH_W * 0.5),
                item.color,
            );
            if !item.symbol.is_empty() {
                frame.fill_text(canvas::Text {
                    content: item.symbol.clone(),
                    position: Point::new(item.symbol_x, y_center),
                    color: tokens.text_primary,
                    size: LEGEND_TEXT_SIZE.into(),
                    font: style::AZERET_MONO,
                    align_x: iced::Alignment::Start.into(),
                    align_y: iced::Alignment::Center.into(),
                    ..Default::default()
                });
            }
            frame.fill_text(canvas::Text {
                content: item.pct.clone(),
                position: Point::new(item.pct_x, y_center),
                color: signed_pct_color(&item.pct, tokens),
                size: LEGEND_TEXT_SIZE.into(),
                font: style::AZERET_MONO,
                align_x: iced::Alignment::Start.into(),
                align_y: iced::Alignment::Center.into(),
                ..Default::default()
            });
        }
    }

    fn fill_crosshair(&self, frame: &mut canvas::Frame, scene: &Scene, tokens: &style::UiTokens) {
        let Some(ci) = scene.cursor else {
            return;
        };
        let ctx = &scene.ctx;
        let plot_rect = ctx.plot_rect();

        let cx = {
            let dx = ci.x_domain.saturating_sub(ctx.min_x) as f32;
            plot_rect.x + dx * ctx.px_per_ms
        };
        let y_span = (ctx.max_pct - ctx.min_pct).max(1e-6);
        let t = ((ci.y_pct - ctx.min_pct) / y_span).clamp(0.0, 1.0);
        let cy = plot_rect.y + plot_rect.height - t * plot_rect.height;

        let stroke = canvas::Stroke {
            line_dash: canvas::LineDash {
                segments: &[4.0, 4.0],
                offset: 8,
            },
            ..canvas::Stroke::default()
                .with_color(tokens.text_secondary.scale_alpha(if tokens.is_dark {
                    0.8
                } else {
                    1.0
                }))
                .with_width(1.0)
        };

        // Vertical
        let mut b = canvas::path::Builder::new();
        b.move_to(Point::new(cx, plot_rect.y));
        b.line_to(Point::new(cx, plot_rect.y + plot_rect.height));
        frame.stroke(&b.build(), stroke);

        // Horizontal
        let mut b = canvas::path::Builder::new();
        b.move_to(Point::new(plot_rect.x, cy));
        b.line_to(Point::new(plot_rect.x + plot_rect.width, cy));
        frame.stroke(&b.build(), stroke);

        let time_str = Self::format_crosshair_time(ci.x_domain, self.timezone);

        let text_col = tokens.text_on_accent;
        let bg_col = tokens.accent;

        let est_w = (time_str.len() as f32) * (TEXT_SIZE * 0.67) + 12.0;
        let label_w = est_w.clamp(100.0, 240.0);
        let label_h = TEXT_SIZE + 6.0;

        if let Some(time_x) = crosshair_badge_center(cx, plot_rect.x, plot_rect.width, label_w) {
            let time_y = plot_rect.y + plot_rect.height + 2.0 + label_h * 0.5;
            frame.fill_rectangle(
                Point::new(time_x - label_w * 0.5, time_y - label_h * 0.5),
                Size::new(label_w, label_h),
                bg_col,
            );
            frame.fill_text(canvas::Text {
                content: time_str,
                position: Point::new(time_x, time_y),
                color: text_col,
                size: TEXT_SIZE.into(),
                font: style::AZERET_MONO,
                align_x: iced::Alignment::Center.into(),
                align_y: iced::Alignment::Center.into(),
                ..Default::default()
            });
        }

        let gutter = ctx.gutter_width();
        let pct_str = format_signed_pct(ci.y_pct, scene.y_step, true);
        let label_h = TEXT_SIZE + 6.0;

        let split_x = plot_rect.x + plot_rect.width;
        let gutter_right = split_x + gutter;

        let ylbl_x_right = gutter_right;
        let Some(ylbl_y) = crosshair_badge_center(cy, plot_rect.y, plot_rect.height, label_h)
        else {
            return;
        };

        frame.fill_rectangle(
            Point::new(split_x + 2.0, ylbl_y - label_h * 0.5),
            Size::new((gutter - 1.0).max(0.0), label_h),
            bg_col,
        );
        frame.fill_text(canvas::Text {
            content: pct_str,
            position: Point::new(ylbl_x_right - 4.0, ylbl_y),
            color: text_col,
            size: TEXT_SIZE.into(),
            font: style::AZERET_MONO,
            align_x: iced::Alignment::End.into(),
            align_y: iced::Alignment::Center.into(),
            ..Default::default()
        });
    }
}

fn crosshair_badge_center(anchor: f32, start: f32, span: f32, size: f32) -> Option<f32> {
    let min = start + size * 0.5;
    let max = start + span - size * 0.5;
    if min <= max && min.is_finite() && max.is_finite() && anchor.is_finite() {
        return Some(anchor.clamp(min, max));
    }
    None
}

fn format_signed_pct(val: f32, step: f32, show_decimals: bool) -> String {
    if !val.is_finite() {
        return "--".to_owned();
    }

    let formatted = super::format_pct(val, step, show_decimals);
    let unsigned = formatted
        .strip_prefix('+')
        .or_else(|| formatted.strip_prefix('-'));
    if let Some(unsigned) = unsigned
        && unsigned
            .strip_suffix('%')
            .is_some_and(|digits| digits.chars().all(|c| c == '0' || c == '.'))
    {
        return unsigned.to_owned();
    }
    formatted
}

fn signed_pct_color(pct: &str, tokens: &style::UiTokens) -> Color {
    if pct.starts_with('+') {
        tokens.positive
    } else if pct.starts_with('-') {
        tokens.negative
    } else {
        tokens.text_secondary
    }
}

fn fill_rect_outline(frame: &mut canvas::Frame, rect: Rectangle, color: Color, width: f32) {
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    let x = rect.x.round();
    let y = rect.y.round();
    let right = (rect.x + rect.width).round();
    let bottom = (rect.y + rect.height).round();
    let w = (right - x).max(0.0);
    let h = (bottom - y).max(0.0);
    let thickness = width.max(1.0);
    frame.fill_rectangle(Point::new(x, y), Size::new(w, thickness), color);
    frame.fill_rectangle(
        Point::new(x, bottom - thickness),
        Size::new(w, thickness),
        color,
    );
    frame.fill_rectangle(Point::new(x, y), Size::new(thickness, h), color);
    frame.fill_rectangle(
        Point::new(right - thickness, y),
        Size::new(thickness, h),
        color,
    );
}

struct EndLabel {
    pos: Point,
    bg_color: Color,
    text_color: Color,
    pct_change: String,
}

fn y_tick_visible(tick: f32, ctx: &PlotContext, plot: Rectangle, end_labels: &[EndLabel]) -> bool {
    let half_txt = TEXT_SIZE * 0.5;
    let y_local = ctx
        .map_y(tick)
        .clamp(half_txt, (plot.height - half_txt).max(half_txt));
    !end_labels.iter().any(|label| {
        let pill_local_y = label.pos.y - plot.y;
        (y_local - pill_local_y).abs() < END_PILL_HEIGHT * 0.5 + half_txt + 1.0
    })
}

fn resolve_end_label_positions(end_labels: &mut [EndLabel], top: f32, bottom: f32) {
    if end_labels.len() <= 1 {
        return;
    }

    let half_h = END_PILL_HEIGHT * 0.5 + 1.0;
    let mut min_y = top + half_h;
    let mut max_y = bottom - half_h;
    if max_y < min_y {
        core::mem::swap(&mut min_y, &mut max_y);
    }

    let preferred_sep = END_PILL_HEIGHT + 2.0;
    let count = end_labels.len() as f32;
    let avail = (max_y - min_y).max(0.0);
    let needed = preferred_sep * (count - 1.0);
    let sep = if needed > avail {
        avail / (count - 1.0)
    } else {
        preferred_sep
    };

    end_labels.sort_by(|a, b| {
        a.pos
            .y
            .partial_cmp(&b.pos.y)
            .unwrap_or(core::cmp::Ordering::Equal)
    });

    let mut prev_y = f32::NAN;
    for (i, label) in end_labels.iter_mut().enumerate() {
        let low = if i == 0 { min_y } else { prev_y + sep };
        let high = max_y - sep * (count - 1.0 - i as f32);
        let target = label.pos.y;
        let y = target.clamp(low, high);
        label.pos.y = y;
        prev_y = y;
    }
}

impl<'a, S, M> From<LineComparison<'a, S>> for Element<'a, M, Theme, Renderer>
where
    S: SeriesLike,
    M: Clone + 'a + 'static + From<LineComparisonEvent>,
{
    fn from(chart: LineComparison<'a, S>) -> Self {
        Element::new(chart)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitZone {
    Plot,
    XAxis,
    YAxis,
    Outside,
}

#[derive(Debug, Clone, Copy)]
struct Regions {
    plot: Rectangle,
    x_axis: Rectangle,
    y_axis: Rectangle,
}

impl Regions {
    fn from_layout(root: Layout<'_>) -> Self {
        let root_bounds = root.bounds();

        // root.children = [ legend band, row, x_axis ]
        let row = root.child(1);
        let x_abs = root.child(2).bounds();

        // row.children  = [ plot, y_axis ]
        let plot_abs = row.child(0).bounds();
        let y_abs = row.child(1).bounds();

        let to_local = |r: Rectangle| Rectangle {
            x: r.x - root_bounds.x,
            y: r.y - root_bounds.y,
            width: r.width,
            height: r.height,
        };

        Regions {
            plot: to_local(plot_abs),
            y_axis: to_local(y_abs),
            x_axis: to_local(x_abs),
        }
    }

    fn is_in_plot(&self, p: Point) -> bool {
        p.x >= self.plot.x
            && p.x <= self.plot.x + self.plot.width
            && p.y >= self.plot.y
            && p.y <= self.plot.y + self.plot.height
    }

    fn is_in_x_axis(&self, p: Point) -> bool {
        p.x >= self.x_axis.x
            && p.x <= self.x_axis.x + self.x_axis.width
            && p.y >= self.x_axis.y
            && p.y <= self.x_axis.y + self.x_axis.height
    }

    fn is_in_y_axis(&self, p: Point) -> bool {
        p.x >= self.y_axis.x
            && p.x <= self.y_axis.x + self.y_axis.width
            && p.y >= self.y_axis.y
            && p.y <= self.y_axis.y + self.y_axis.height
    }

    fn hit_test(&self, p: Point) -> HitZone {
        if self.is_in_plot(p) {
            HitZone::Plot
        } else if self.is_in_x_axis(p) {
            HitZone::XAxis
        } else if self.is_in_y_axis(p) {
            HitZone::YAxis
        } else {
            HitZone::Outside
        }
    }
}

struct PlotContext {
    regions: Regions,
    min_x: u64,
    max_x: u64,
    min_pct: f32,
    max_pct: f32,
    px_per_ms: f32,
}

impl PlotContext {
    fn plot_rect(&self) -> Rectangle {
        self.regions.plot
    }

    fn gutter_width(&self) -> f32 {
        self.regions.y_axis.width
    }

    fn map_x(&self, x: u64) -> f32 {
        let dx = x.saturating_sub(self.min_x) as f32;
        dx * self.px_per_ms
    }

    fn map_y(&self, pct: f32) -> f32 {
        let span = (self.max_pct - self.min_pct).max(1e-6);
        let t = (pct - self.min_pct) / span;
        let plot = self.plot_rect();
        plot.height - t.clamp(0.0, 1.0) * plot.height
    }
}

#[derive(Clone, Copy)]
struct CursorInfo {
    x_domain: u64,
    y_pct: f32,
}

struct Scene {
    ctx: PlotContext,
    y_ticks: Vec<f32>,
    y_labels: Vec<String>,
    end_labels: Vec<EndLabel>,
    cursor: Option<CursorInfo>,
    reserved_y: Option<Rectangle>,
    y_step: f32,
    legend: Option<LegendLayout>,
}

const LEGEND_ELLIPSIS: &str = "...";

fn legend_series_symbol<S: SeriesLike>(series: &S) -> String {
    series.ticker_info().ticker.display_symbol_and_type().0
}

fn truncate_legend_label(label: &str, max_chars: usize) -> String {
    let len = label.chars().count();
    if len <= max_chars {
        return label.to_owned();
    }
    let ellipsis_len = LEGEND_ELLIPSIS.chars().count();
    if max_chars <= ellipsis_len {
        return label.chars().take(max_chars).collect();
    }
    let mut truncated = String::with_capacity(max_chars);
    truncated.extend(label.chars().take(max_chars - ellipsis_len));
    truncated.push_str(LEGEND_ELLIPSIS);
    truncated
}

fn visible_baseline_and_last<S: SeriesLike>(series: &S, ctx: &PlotContext) -> Option<(f32, f32)> {
    let pts = series.points();
    if pts.is_empty() {
        return None;
    }
    let last_vis = pts
        .iter()
        .rev()
        .find(|(x, _)| *x >= ctx.min_x && *x <= ctx.max_x)?;
    let y1 = last_vis.1;
    let idx_right = pts.iter().position(|(x, _)| *x >= ctx.min_x)?;
    let y0 = match idx_right {
        0 => pts[0].1,
        i => {
            let (x0, y0) = pts[i - 1];
            let (x1, y1) = pts[i];
            let dx = x1.saturating_sub(x0) as f32;
            if dx > 0.0 {
                let t = (ctx.min_x.saturating_sub(x0)) as f32 / dx;
                y0 + (y1 - y0) * t.clamp(0.0, 1.0)
            } else {
                y0
            }
        }
    };
    if y0 == 0.0 {
        return None;
    }
    Some((y0, y1))
}

fn legend_pct_for_series<S: SeriesLike>(series: &S, ctx: &PlotContext, step: f32) -> String {
    visible_baseline_and_last(series, ctx)
        .map(|(y0, y1)| format_signed_pct(((y1 / y0) - 1.0) * 100.0, step, true))
        .unwrap_or_else(|| "--".to_owned())
}

fn end_pill_rect(plot_right_x: f32, gutter: f32, pct_label: &str, center_y: f32) -> Rectangle {
    let max_w = (gutter - END_PILL_INSET * 2.0).max(0.0);
    let text_w = pct_label.chars().count() as f32 * LEGEND_CHAR_W;
    let pill_w = (text_w + 10.0).min(max_w).max(0.0);
    Rectangle {
        x: plot_right_x + (gutter - pill_w) * 0.5,
        y: center_y - END_PILL_HEIGHT * 0.5,
        width: pill_w,
        height: END_PILL_HEIGHT,
    }
}

#[derive(Debug, Clone)]
struct LegendItemLayout {
    swatch_center: Point,
    symbol: String,
    pct: String,
    symbol_x: f32,
    pct_x: f32,
    color: Color,
}

#[derive(Debug, Clone)]
struct LegendLayout {
    bg: Rectangle,
    items: Vec<LegendItemLayout>,
}

#[cfg(test)]
mod crosshair_badge_tests {
    use super::crosshair_badge_center;

    #[test]
    fn badge_fits_only_when_the_plot_can_contain_it() {
        assert_eq!(crosshair_badge_center(50.0, 0.0, 99.0, 100.0), None);
        assert_eq!(crosshair_badge_center(20.0, 10.0, 100.0, 100.0), Some(60.0));
        assert_eq!(
            crosshair_badge_center(230.0, 10.0, 200.0, 100.0),
            Some(160.0)
        );
        assert_eq!(crosshair_badge_center(f32::NAN, 0.0, 100.0, 100.0), None);
    }
}

#[cfg(test)]
mod legend_tests {
    use super::*;
    use crate::widget::chart::Series;
    use exchange::adapter::Exchange;
    use exchange::{Ticker, Timeframe};

    fn ticker(symbol: &str, exchange: Exchange, display: Option<&str>) -> TickerInfo {
        let ticker = match display {
            Some(display) => Ticker::new_with_display(symbol, exchange, Some(display)),
            None => Ticker::new(symbol, exchange),
        };
        TickerInfo::new(ticker, 0.01, 0.001, None)
    }

    fn context(plot_width: f32) -> PlotContext {
        PlotContext {
            regions: Regions {
                plot: Rectangle {
                    x: 0.0,
                    y: 0.0,
                    width: plot_width,
                    height: 300.0,
                },
                x_axis: Rectangle {
                    x: 0.0,
                    y: 300.0,
                    width: plot_width,
                    height: X_AXIS_HEIGHT,
                },
                y_axis: Rectangle {
                    x: plot_width,
                    y: 0.0,
                    width: Y_AXIS_GUTTER,
                    height: 300.0,
                },
            },
            min_x: 0,
            max_x: 1_000,
            min_pct: -1.0,
            max_pct: 1.0,
            px_per_ms: plot_width / 1_000.0,
        }
    }

    fn series_with_points(symbol: &str, color: Color, start: f32, end: f32) -> Series {
        let mut series = Series::new(ticker(symbol, Exchange::BinanceLinear, None), color, None);
        series.points = vec![(0, start), (500, (start + end) * 0.5), (1_000, end)];
        series
    }

    #[test]
    fn legend_strip_is_single_line_and_fits_items() {
        let series = [
            series_with_points("BTCUSDT", Color::WHITE, 100.0, 101.4),
            series_with_points("ETHUSDT", Color::WHITE, 100.0, 99.15),
        ];
        let comparison = LineComparison::new(&series, Timeframe::M5);
        let ctx = context(360.0);
        let layout = comparison
            .compute_legend_layout(&ctx, 0.1)
            .expect("legend layout");
        assert_eq!(layout.bg.height, LEGEND_HEIGHT);
        assert_eq!(layout.items.len(), 2);
        assert!(layout.bg.y + layout.bg.height <= LEGEND_BAND_HEIGHT);
        assert!(layout.bg.x >= ctx.regions.plot.x + LEGEND_MARGIN);
        assert!(
            layout.bg.x + layout.bg.width <= ctx.regions.plot.x + 360.0 - LEGEND_MARGIN + 0.001
        );
        let y_center = layout.bg.y + layout.bg.height * 0.5;
        for item in &layout.items {
            assert_eq!(item.swatch_center.y, y_center);
            assert!(item.swatch_center.x >= layout.bg.x + LEGEND_PADDING);
            assert!(item.symbol_x >= item.swatch_center.x + LEGEND_SWATCH_W * 0.5);
            assert!(item.pct_x > item.symbol_x);
            let pct_end = item.pct_x + item.pct.chars().count() as f32 * LEGEND_CHAR_W;
            assert!(pct_end <= layout.bg.x + layout.bg.width - LEGEND_PADDING + 0.001);
        }
        assert_eq!(layout.items[0].pct, "+1.40%");
        assert_eq!(layout.items[1].pct, "-0.85%");
    }

    #[test]
    fn long_legend_labels_are_truncated_with_ellipsis() {
        let truncated = truncate_legend_label("HyperliquidSpot:HYPEUSDC", 16);
        assert_eq!(truncated.chars().count(), 16);
        assert!(truncated.ends_with("..."));
        assert_eq!(truncate_legend_label("short", 16), "short");
        assert_eq!(truncate_legend_label("abcdef", 2), "ab");
    }

    #[test]
    fn legend_strip_truncates_long_symbols_and_keeps_pct_value() {
        let mut series = Series::new(
            ticker("@107", Exchange::HyperliquidSpot, Some("HYPEUSDC")),
            Color::WHITE,
            None,
        );
        series.points = vec![(0, 100.0), (1_000, 99.0)];
        let series = [series];
        let comparison = LineComparison::new(&series, Timeframe::M5);
        let ctx = context(96.0);
        let layout = comparison
            .compute_legend_layout(&ctx, 0.1)
            .expect("legend layout");
        let item = &layout.items[0];
        assert!(item.symbol.chars().count() <= 3);
        assert_eq!(item.pct, "-1.00%");
    }

    #[test]
    fn compact_legend_stays_inside_narrow_plot_widths() {
        let series = [
            series_with_points("BTCUSDT", Color::WHITE, 100.0, 101.0),
            series_with_points("ETHUSDT", Color::WHITE, 100.0, 99.0),
            Series::new(
                ticker("@107", Exchange::HyperliquidSpot, Some("HYPEUSDC")),
                Color::WHITE,
                None,
            ),
        ];
        let comparison = LineComparison::new(&series, Timeframe::M5);
        for plot_width in [320.0, 160.0, 96.0, 70.0] {
            let ctx = context(plot_width);
            let Some(layout) = comparison.compute_legend_layout(&ctx, 0.1) else {
                continue;
            };
            assert!(layout.bg.x >= ctx.regions.plot.x + LEGEND_MARGIN);
            assert!(
                layout.bg.x + layout.bg.width
                    <= ctx.regions.plot.x + plot_width - LEGEND_MARGIN + 0.001
            );
            assert!(layout.bg.x + layout.bg.width < ctx.regions.y_axis.x);
            for item in &layout.items {
                let pct_end = item.pct_x + item.pct.chars().count() as f32 * LEGEND_CHAR_W;
                assert!(item.symbol_x >= layout.bg.x + LEGEND_PADDING);
                assert!(pct_end <= layout.bg.x + layout.bg.width - LEGEND_PADDING + 0.001);
            }
        }
    }

    #[test]
    fn overlapping_end_labels_separate_vertically() {
        let mut labels = vec![
            EndLabel {
                pos: Point::new(500.0, 100.0),
                bg_color: Color::WHITE,
                text_color: Color::BLACK,
                pct_change: "+1.00%".to_owned(),
            },
            EndLabel {
                pos: Point::new(500.0, 101.0),
                bg_color: Color::WHITE,
                text_color: Color::BLACK,
                pct_change: "-0.50%".to_owned(),
            },
        ];

        resolve_end_label_positions(&mut labels, 0.0, 200.0);

        let mut ys = labels.iter().map(|label| label.pos.y).collect::<Vec<_>>();
        ys.sort_by(f32::total_cmp);
        assert!(ys[1] - ys[0] >= END_PILL_HEIGHT + 2.0 - 0.001);
        assert!(ys[0] >= END_PILL_HEIGHT * 0.5);
        assert!(ys[1] <= 200.0 - END_PILL_HEIGHT * 0.5);
    }

    #[test]
    fn right_axis_pills_stay_inside_gutter() {
        for pct in ["+1.40%", "-0.85%", "+123.45%"] {
            let rect = end_pill_rect(500.0, Y_AXIS_GUTTER, pct, 100.0);
            assert!(rect.x >= 500.0 + END_PILL_INSET - 0.001);
            assert!(rect.x + rect.width <= 500.0 + Y_AXIS_GUTTER - END_PILL_INSET + 0.001);
            assert_eq!(rect.height, END_PILL_HEIGHT);
        }
    }
}

#[cfg(test)]
mod signed_pct_formatting_tests {
    use super::format_signed_pct;

    #[test]
    fn signed_pct_uses_explicit_signs_defines_zero_and_handles_non_finite() {
        assert_eq!(format_signed_pct(3.418, 0.1, true), "+3.42%");
        assert_eq!(format_signed_pct(-1.184, 0.1, true), "-1.18%");
        assert_eq!(format_signed_pct(0.0, 0.1, true), "0.00%");
        assert_eq!(format_signed_pct(-0.0, 0.1, true), "0.00%");
        assert_eq!(format_signed_pct(0.0001, 0.1, true), "0.00%");
        assert_eq!(format_signed_pct(-0.0001, 0.1, true), "0.00%");
        assert_eq!(format_signed_pct(f32::NAN, 0.1, true), "--");
        assert_eq!(format_signed_pct(f32::INFINITY, 0.1, true), "--");
        assert_eq!(format_signed_pct(f32::NEG_INFINITY, 0.1, true), "--");
    }
}

#[cfg(test)]
mod series_tag_contrast_tests {
    use crate::style;
    use data::config::theme::contrast_ratio;
    use iced::Color;

    #[test]
    fn series_tag_text_chooses_a_contrast_checked_foreground() {
        let backgrounds = [
            Color::from_rgb8(0x51, 0xD8, 0xD2),
            Color::from_rgb8(0xE1, 0xBD, 0x65),
            Color::from_rgb8(0x38, 0xC9, 0x9A),
            Color::from_rgb8(0xE1, 0x6B, 0x79),
            Color::from_rgb8(0x7A, 0xA2, 0xF7),
            Color::from_rgb8(0xBB, 0x9A, 0xF7),
            Color::from_rgb8(0x0B, 0x11, 0x18),
            Color::from_rgb8(0xE4, 0xED, 0xF5),
            Color::from_rgb8(0x80, 0x80, 0x80),
        ];
        for background in backgrounds {
            let chosen = style::readable_text_on(background, Color::WHITE, 4.5);
            assert!(chosen == Color::WHITE || chosen == Color::BLACK);
            let chosen_ratio = contrast_ratio(chosen, background);
            let other = if chosen == Color::WHITE {
                Color::BLACK
            } else {
                Color::WHITE
            };
            assert!(chosen_ratio >= 4.5);
            assert!(chosen_ratio >= contrast_ratio(other, background));
        }
        assert_eq!(
            style::readable_text_on(Color::from_rgb8(0x51, 0xD8, 0xD2), Color::WHITE, 4.5),
            Color::BLACK
        );
        assert_eq!(
            style::readable_text_on(Color::from_rgb8(0x0B, 0x11, 0x18), Color::WHITE, 4.5),
            Color::WHITE
        );
    }
}
