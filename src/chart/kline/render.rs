use super::KlineChart;
use super::drawing;
use super::overlay::{self, ChartMapping, OverlayViewport, bubbles::volume_bubble_effective_range};
use crate::chart::{Basis, Chart, Interaction, Message, PlotData, TEXT_SIZE, ViewState};
use crate::style;
use data::chart::KlineChartKind;
use data::chart::indicator::KlineIndicator;
use data::chart::kline::{BubbleVolumeSummary, KlineDataPoint, KlineTrades};
use data::config::theme::mix_color;
use data::util::abbr_large_numbers;
use exchange::unit::Price;
use exchange::{Kline, TickerInfo, UnixMs};
use iced::theme::Palette;
use iced::widget::canvas::{self, Event, Geometry};
use iced::{Alignment, Color, Point, Rectangle, Renderer, Size, Theme, Vector, mouse};

mod footprint;

use self::footprint::{
    ContentGaps, FootprintCellLayout, draw_all_npocs, draw_clusters, imbalance_study,
};
pub(super) use self::footprint::{FootprintSummaryLayout, price_padding_from_pixels};

impl canvas::Program<Message> for KlineChart {
    type State = drawing::CanvasState;

    fn update(
        &self,
        interaction: &mut drawing::CanvasState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        self.drawing_canvas_update(interaction, event, bounds, cursor)
    }

    fn draw(
        &self,
        interaction: &drawing::CanvasState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let chart = self.state();

        if chart.bounds.width == 0.0 {
            return vec![];
        }

        let palette = theme.palette();

        let klines = self.draw_kline_geometry(renderer, bounds, palette);
        let crosshair =
            self.draw_crosshair_geometry(interaction, renderer, theme, bounds, cursor, palette);
        let mut geometries = vec![klines, crosshair];
        geometries.extend(self.draw_drawings(renderer, theme, bounds));
        geometries
    }

    fn mouse_interaction(
        &self,
        interaction: &drawing::CanvasState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        match &interaction.navigation {
            Interaction::Panning { .. } => mouse::Interaction::Grabbing,
            Interaction::Zoomin { .. } => mouse::Interaction::ZoomIn,
            Interaction::None | Interaction::Ruler { .. } => {
                if cursor.is_over(bounds) {
                    if self.drawings.active_tool != data::chart::kline::drawing::DrawingTool::Select
                    {
                        mouse::Interaction::Pointer
                    } else if self.drawings.selected.is_some() {
                        mouse::Interaction::default()
                    } else {
                        mouse::Interaction::Crosshair
                    }
                } else {
                    mouse::Interaction::default()
                }
            }
        }
    }
}

impl KlineChart {
    fn draw_kline_geometry(
        &self,
        renderer: &Renderer,
        bounds: Rectangle,
        palette: &Palette,
    ) -> Geometry {
        let chart = self.state();
        let bounds_size = bounds.size();

        chart.cache.main.draw(renderer, bounds_size, |frame| {
            let center = Vector::new(bounds.width / 2.0, bounds.height / 2.0);

            frame.translate(center);
            frame.scale(chart.scaling);
            frame.translate(chart.translation);

            let region = chart.visible_region(frame.size());
            let (earliest, latest) = chart.interval_range(&region);

            draw_chart_grid(
                frame,
                palette,
                region,
                chart.cell_width,
                chart.cell_height,
                chart.scaling,
            );

            match &self.kind {
                KlineChartKind::Footprint { .. } => {
                    self.draw_footprint_chart(frame, palette, region, earliest, latest);
                }
                KlineChartKind::Candles => {
                    self.draw_candles_chart(frame, palette, region, earliest, latest);
                }
            }

            chart.draw_last_price_line(frame, palette, region);
        })
    }

    fn draw_footprint_chart(
        &self,
        frame: &mut canvas::Frame,
        palette: &Palette,
        region: Rectangle,
        earliest: u64,
        latest: u64,
    ) {
        let chart = self.state();
        let price_to_y = |price| chart.price_to_y(price);
        let interval_to_x = |interval| chart.interval_to_x(interval);

        let KlineChartKind::Footprint {
            clusters,
            scaling,
            studies,
        } = &self.kind
        else {
            return;
        };

        let (highest, lowest) = chart.price_range(&region);

        let max_cluster_qty = self.calc_qty_scales(
            earliest,
            latest,
            highest,
            lowest,
            chart.tick_size,
            *clusters,
        );

        let candle_width = 0.1 * chart.cell_width;
        let content_spacing = ContentGaps::from_view(candle_width, chart.scaling);
        let imbalance = imbalance_study(studies);

        let cell_layout = FootprintCellLayout {
            cell_w: chart.cell_width,
            cell_h: chart.cell_height,
            candle_w: candle_width,
            pal: palette,
            cluster: *clusters,
            gaps: content_spacing,
        };

        draw_all_npocs(
            &self.data_source,
            frame,
            price_to_y,
            interval_to_x,
            &cell_layout,
            studies,
            earliest,
            latest,
            imbalance.is_some(),
        );

        render_data_source(
            &self.data_source,
            frame,
            earliest,
            latest,
            interval_to_x,
            |frame, x_position, kline, trades, _summary| {
                let individual_max = trades.max_cluster_qty_all(cell_layout.cluster);
                let cluster_scaling = scaling.effective_qty(max_cluster_qty, individual_max);

                draw_clusters(
                    frame,
                    price_to_y,
                    x_position,
                    &cell_layout,
                    chart.scaling,
                    cluster_scaling,
                    self.tick_size(),
                    self.visual_config.show_footprint_summary,
                    imbalance,
                    kline,
                    trades,
                    region,
                    self.visual_config.footprint_auto_grouping,
                );
            },
        );
    }

    fn draw_candles_chart(
        &self,
        frame: &mut canvas::Frame,
        palette: &Palette,
        region: Rectangle,
        earliest: u64,
        latest: u64,
    ) {
        let chart = self.state();
        let price_to_y = |price| chart.price_to_y(price);
        let interval_to_x = |interval| chart.interval_to_x(interval);

        let candle_width = chart.cell_width * 0.8;
        let chart_interval_ms = match chart.basis {
            Basis::Time(interval) => interval.to_milliseconds(),
            Basis::Tick(_) => 60_000,
        };
        let proxy_asset = exchange::options::resolve_options_underlying(chart.ticker_info.ticker);
        let (visible_high, visible_low) = chart.price_range(&region);
        let mapping = ChartMapping::new(interval_to_x, price_to_y);
        let gex_levels = self.visual_config.gex_levels();
        let gex_render = overlay::gex::GexRenderContext {
            mapping,
            viewport: OverlayViewport::new(region, chart.scaling),
            history: &self.gex_history,
            proxy_history: &self.gex_proxy_history,
            freshness: self.gex_freshness,
            render_cache: &self.gex_render_cache,
            config: &gex_levels,
            visible_latest_time: latest,
            latest_candle_time: chart.latest_x,
            latest_market_data_time: self.latest_market_data_time.as_u64(),
            bucket_ms: chart_interval_ms,
            proxy_asset,
            visible_low: visible_low.to_f64(),
            visible_high: visible_high.to_f64(),
            palette,
        };
        let profile_ctx = overlay::session_profile::SessionProfileRenderContext::new(
            mapping,
            chart.cell_height,
            palette,
        );

        self.draw_candle_background_overlays(
            frame,
            palette,
            region,
            earliest,
            latest,
            &mapping,
            &profile_ctx,
            &gex_render,
        );

        let volume_bubbles = self.visual_config.volume_bubbles;
        let bubbles_enabled =
            volume_bubbles.enabled && self.indicator_enabled(KlineIndicator::VolumeBubbles);
        if !bubbles_enabled {
            self.rendered_volume_bubbles.borrow_mut().clear();
        }
        let volume_bubble_range = bubbles_enabled
            .then(|| match &self.data_source {
                PlotData::TimeBased(timeseries) => {
                    timeseries.latest_timestamp().and_then(|latest| {
                        volume_bubble_effective_range(
                            latest,
                            timeseries.interval.to_milliseconds(),
                            UnixMs::now(),
                            &volume_bubbles,
                        )
                    })
                }
                PlotData::TickBased(_) => None,
            })
            .flatten();
        render_data_source(
            &self.data_source,
            frame,
            earliest,
            latest,
            interval_to_x,
            |frame, x_position, kline, _trades, _summary| {
                draw_candle_dp(frame, price_to_y, candle_width, palette, x_position, kline);
            },
        );

        self.draw_candle_foreground_overlays(
            frame,
            palette,
            region,
            earliest,
            latest,
            mapping,
            &gex_render,
            volume_bubble_range,
        );
    }

    fn draw_candle_background_overlays<X, Y>(
        &self,
        frame: &mut canvas::Frame,
        palette: &Palette,
        region: Rectangle,
        earliest: u64,
        latest: u64,
        mapping: &ChartMapping<X, Y>,
        profile_ctx: &overlay::session_profile::SessionProfileRenderContext<'_, X, Y>,
        gex_render: &overlay::gex::GexRenderContext<'_, X, Y>,
    ) where
        X: Fn(u64) -> f32 + Copy,
        Y: Fn(Price) -> f32 + Copy,
    {
        let chart = self.state();
        let svp = self.visual_config.session_volume_profile;

        if self.indicator_enabled(KlineIndicator::GexLevels)
            && (self.gex_snapshot.is_some() || !self.gex_proxy_history.is_empty())
        {
            overlay::gex::draw_gex_overlay_background(frame, gex_render);
        }
        if self.indicator_enabled(KlineIndicator::Tpo) {
            super::tpo::draw(
                &self.data_source,
                frame,
                earliest,
                latest,
                mapping.time_to_x,
                mapping.price_to_y,
                chart.tick_size,
                chart.scaling,
                &self.visual_config.tpo,
                palette,
            );
        }
        if self.indicator_enabled(KlineIndicator::SessionVolumeProfile) {
            overlay::session_profile::draw_session_volume_profiles(
                &self.data_source,
                frame,
                earliest,
                latest,
                profile_ctx,
                chart.tick_size,
                &svp,
            );
        }
        for (from, to, config) in self.fixed_volume_profiles() {
            if self.fixed_volume_profile_ready(from, to) {
                overlay::session_profile::draw_fixed_range_volume_profile(
                    &self.data_source,
                    frame,
                    from,
                    to,
                    profile_ctx,
                    chart.tick_size,
                    &config,
                );
            } else {
                overlay::session_profile::draw_partial_fixed_range_volume_profile(
                    &self.data_source,
                    frame,
                    from,
                    to,
                    profile_ctx,
                    chart.tick_size,
                    &config,
                );
            }
        }
        if self.indicator_enabled(KlineIndicator::Vwap) {
            overlay::vwap::draw_vwap_overlay(
                &self.data_source,
                frame,
                earliest,
                latest,
                mapping,
                region,
                &self.visual_config.vwap,
                palette,
            );
        }
    }

    fn draw_candle_foreground_overlays<X, Y>(
        &self,
        frame: &mut canvas::Frame,
        palette: &Palette,
        region: Rectangle,
        earliest: u64,
        latest: u64,
        mapping: ChartMapping<X, Y>,
        gex_render: &overlay::gex::GexRenderContext<'_, X, Y>,
        volume_bubble_range: Option<(UnixMs, UnixMs)>,
    ) where
        X: Fn(u64) -> f32 + Copy,
        Y: Fn(Price) -> f32 + Copy,
    {
        if self.indicator_enabled(KlineIndicator::GexLevels) && !self.gex_proxy_history.is_empty() {
            overlay::gex::draw_gex_proxy_zone_cores(frame, gex_render);
        }
        if let Some((bubble_from, bubble_to)) = volume_bubble_range {
            self.draw_volume_bubbles(
                frame,
                palette,
                region,
                earliest.max(bubble_from.as_u64()),
                latest.min(bubble_to.as_u64()),
                mapping,
            );
        }
        if self.indicator_enabled(KlineIndicator::GexLevels)
            && let Some(snapshot) = &self.gex_snapshot
        {
            overlay::gex::draw_gex_overlay_foreground(frame, gex_render, snapshot);
        }
    }

    fn draw_volume_bubbles<X, Y>(
        &self,
        frame: &mut canvas::Frame,
        palette: &Palette,
        region: Rectangle,
        earliest: u64,
        latest: u64,
        mapping: ChartMapping<X, Y>,
    ) where
        X: Fn(u64) -> f32 + Copy,
        Y: Fn(Price) -> f32 + Copy,
    {
        let chart = self.state();
        let volume_bubbles = self.visual_config.volume_bubbles;
        let bubble_ctx = overlay::bubbles::VolumeBubbleRenderContext {
            mapping,
            viewport: OverlayViewport::new(region, chart.scaling),
            palette,
            config: &volume_bubbles,
            price_step: chart.tick_size,
            candle_width: chart.cell_width,
            stabilized_threshold: &self.stabilized_bubble_threshold,
            now: UnixMs::now(),
        };
        let bubbles = overlay::bubbles::build_rendered_volume_bubbles(
            &self.data_source,
            earliest,
            latest,
            &bubble_ctx,
        );
        overlay::bubbles::draw_rendered_volume_bubbles(frame, &bubbles, &bubble_ctx);
        *self.rendered_volume_bubbles.borrow_mut() = bubbles;
    }

    fn draw_crosshair_geometry(
        &self,
        interaction: &drawing::CanvasState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
        palette: &Palette,
    ) -> Geometry {
        let chart = self.state();
        let bounds_size = bounds.size();

        chart.cache.crosshair.draw(renderer, bounds_size, |frame| {
            let visible_region = chart.visible_region(bounds_size);
            let visible_range = chart.interval_range(&visible_region);
            let ohlc_card_x = 8.0;

            if let Some(cursor_position) = cursor.position_in(bounds) {
                let (_, rounded_aggregation) = chart.draw_crosshair(
                    frame,
                    theme,
                    bounds_size,
                    cursor_position,
                    &interaction.navigation,
                );
                if !self.draw_cursor_tooltips(frame, palette, chart, cursor_position, bounds_size) {
                    draw_crosshair_tooltip(
                        &self.data_source,
                        &chart.ticker_info,
                        frame,
                        palette,
                        chart.basis,
                        Some(rounded_aggregation),
                        visible_range,
                        ohlc_card_x,
                        bounds_size.width,
                    );
                }
            } else if self.visual_config.data_labels_always_visible {
                draw_crosshair_tooltip(
                    &self.data_source,
                    &chart.ticker_info,
                    frame,
                    palette,
                    chart.basis,
                    None,
                    visible_range,
                    ohlc_card_x,
                    bounds_size.width,
                );
            }
        })
    }

    fn draw_cursor_tooltips(
        &self,
        frame: &mut canvas::Frame,
        palette: &Palette,
        chart: &ViewState,
        cursor_position: Point,
        bounds_size: Size,
    ) -> bool {
        let gex_config = self.visual_config.gex_levels();
        let gex_tooltip = overlay::gex::GexTooltipContext {
            chart,
            history: &self.gex_history,
            proxy_history: &self.gex_proxy_history,
            render_cache: &self.gex_render_cache,
            config: &gex_config,
            latest_market_data_time: self.latest_market_data_time,
            cursor: cursor_position,
            bounds: bounds_size,
            palette,
        };
        let bubble_hover = overlay::bubbles::VolumeBubbleHoverContext {
            viewport: OverlayViewport::new(
                Rectangle::new(Point::ORIGIN, bounds_size),
                chart.scaling,
            ),
            translation: chart.translation,
            palette,
            ticker_info: &chart.ticker_info,
            config: &self.visual_config.volume_bubbles,
            cursor: cursor_position,
            bounds: bounds_size,
        };
        let bubbles = self.rendered_volume_bubbles.borrow();
        if let Some(bubble) = overlay::bubbles::hit_test_volume_bubbles(&bubbles, &bubble_hover) {
            overlay::bubbles::draw_hovered_volume_bubble(frame, bubble, &bubble_hover);
            overlay::bubbles::draw_volume_bubble_tooltip(frame, bubble, &bubble_hover);
            true
        } else {
            gex_config.show_hover_tooltip
                && self.indicator_enabled(KlineIndicator::GexLevels)
                && overlay::gex::draw_gex_hover_tooltip(frame, &gex_tooltip)
        }
    }
}

const MIN_CANDLE_BODY_HEIGHT: f32 = 1.0;
const CANDLE_WICK_WIDTH_RATIO: f32 = 0.16;
const CANDLE_WICK_MIN_WIDTH: f32 = 1.0;
const CANDLE_WICK_MAX_WIDTH: f32 = 2.0;
const CANDLE_WICK_ALPHA: f32 = 0.78;
const CANDLE_BORDER_WIDTH_RATIO: f32 = 0.08;
const CANDLE_BORDER_MIN_WIDTH: f32 = 0.5;
const CANDLE_BORDER_MAX_WIDTH: f32 = 1.0;

const GRID_MIN_SPACING_PX: f32 = 28.0;
const GRID_LINE_ALPHA_DARK: f32 = 0.36;
const GRID_LINE_ALPHA_LIGHT: f32 = 0.50;

fn grid_step(cell_size: f32, scaling: f32, min_px: f32) -> f32 {
    if cell_size <= 0.0 || scaling <= 0.0 || min_px <= 0.0 {
        return 0.0;
    }

    let min_step = min_px / scaling;
    cell_size * (min_step / cell_size).ceil().max(1.0)
}

fn draw_chart_grid(
    frame: &mut canvas::Frame,
    palette: &Palette,
    region: Rectangle,
    cell_width: f32,
    cell_height: f32,
    scaling: f32,
) {
    let col_step = grid_step(cell_width, scaling, GRID_MIN_SPACING_PX);
    let row_step = grid_step(cell_height, scaling, GRID_MIN_SPACING_PX);
    if col_step <= 0.0 || row_step <= 0.0 {
        return;
    }

    let hairline = 1.0 / scaling;
    let grid_color = palette
        .background
        .strong
        .color
        .scale_alpha(if palette.is_dark {
            GRID_LINE_ALPHA_DARK
        } else {
            GRID_LINE_ALPHA_LIGHT
        });
    let left = region.x;
    let right = region.x + region.width;
    let top = region.y;
    let bottom = region.y + region.height;

    let mut x = (left / col_step).ceil() * col_step;
    while x <= right {
        frame.fill_rectangle(
            Point::new(x, top),
            Size::new(hairline, region.height),
            grid_color,
        );
        x += col_step;
    }

    let mut y = (top / row_step).ceil() * row_step;
    while y <= bottom {
        frame.fill_rectangle(
            Point::new(left, y),
            Size::new(region.width, hairline),
            grid_color,
        );
        y += row_step;
    }
}

fn candle_body_span(y_open: f32, y_close: f32) -> (f32, f32) {
    let body_height = (y_open - y_close).abs();
    if body_height < MIN_CANDLE_BODY_HEIGHT {
        let center = (y_open + y_close) / 2.0;
        (
            center - MIN_CANDLE_BODY_HEIGHT / 2.0,
            MIN_CANDLE_BODY_HEIGHT,
        )
    } else {
        (y_open.min(y_close), body_height)
    }
}

fn candle_border_color(body_color: Color, palette: &Palette) -> Color {
    if palette.is_dark {
        mix_color(Color::WHITE, body_color, 0.22)
    } else {
        mix_color(Color::BLACK, body_color, 0.18)
    }
}

fn draw_candle_dp(
    frame: &mut canvas::Frame,
    price_to_y: impl Fn(Price) -> f32,
    candle_width: f32,
    palette: &Palette,
    x_position: f32,
    kline: &Kline,
) {
    let y_open = price_to_y(kline.open);
    let y_high = price_to_y(kline.high);
    let y_low = price_to_y(kline.low);
    let y_close = price_to_y(kline.close);

    let body_color = if kline.close >= kline.open {
        palette.success.base.color
    } else {
        palette.danger.base.color
    };
    let half_width = candle_width / 2.0;

    let wick_width = (candle_width * CANDLE_WICK_WIDTH_RATIO)
        .clamp(CANDLE_WICK_MIN_WIDTH, CANDLE_WICK_MAX_WIDTH);
    frame.fill_rectangle(
        Point::new(x_position - wick_width / 2.0, y_high),
        Size::new(wick_width, (y_high - y_low).abs()),
        body_color.scale_alpha(CANDLE_WICK_ALPHA),
    );

    let (body_top, body_height) = candle_body_span(y_open, y_close);
    let border_color = candle_border_color(body_color, palette);

    if (y_open - y_close).abs() < MIN_CANDLE_BODY_HEIGHT {
        frame.fill_rectangle(
            Point::new(x_position - half_width, body_top),
            Size::new(candle_width, body_height),
            border_color,
        );
        return;
    }

    frame.fill_rectangle(
        Point::new(x_position - half_width, body_top),
        Size::new(candle_width, body_height),
        body_color,
    );

    let border_width = (candle_width * CANDLE_BORDER_WIDTH_RATIO)
        .clamp(CANDLE_BORDER_MIN_WIDTH, CANDLE_BORDER_MAX_WIDTH);
    frame.fill_rectangle(
        Point::new(x_position - half_width, body_top),
        Size::new(candle_width, border_width),
        border_color,
    );
    if body_height > border_width {
        frame.fill_rectangle(
            Point::new(
                x_position - half_width,
                body_top + body_height - border_width,
            ),
            Size::new(candle_width, border_width),
            border_color,
        );
    }
    frame.fill_rectangle(
        Point::new(x_position - half_width, body_top),
        Size::new(border_width, body_height),
        border_color,
    );
    frame.fill_rectangle(
        Point::new(x_position + half_width - border_width, body_top),
        Size::new(border_width, body_height),
        border_color,
    );
}

fn render_data_source<F>(
    data_source: &PlotData<KlineDataPoint>,
    frame: &mut canvas::Frame,
    earliest: u64,
    latest: u64,
    interval_to_x: impl Fn(u64) -> f32,
    draw_fn: F,
) where
    F: Fn(&mut canvas::Frame, f32, &Kline, &KlineTrades, &BubbleVolumeSummary),
{
    match data_source {
        PlotData::TickBased(tick_aggr) => {
            let earliest = earliest as usize;
            let latest = latest as usize;

            tick_aggr
                .datapoints
                .iter()
                .rev()
                .enumerate()
                .filter(|(index, _)| *index <= latest && *index >= earliest)
                .for_each(|(index, tick_aggr)| {
                    let x_position = interval_to_x(index as u64);

                    draw_fn(
                        frame,
                        x_position,
                        &tick_aggr.kline,
                        &tick_aggr.footprint,
                        &BubbleVolumeSummary::default(),
                    );
                });
        }
        PlotData::TimeBased(timeseries) => {
            if latest < earliest {
                return;
            }

            timeseries
                .datapoints
                .range(UnixMs::new(earliest)..=UnixMs::new(latest))
                .for_each(|(timestamp, dp)| {
                    let x_position = interval_to_x(timestamp.as_u64());

                    draw_fn(
                        frame,
                        x_position,
                        &dp.kline,
                        &dp.footprint,
                        &dp.bubble_summary,
                    );
                });
        }
    }
}

pub(super) fn draw_cluster_text(
    frame: &mut canvas::Frame,
    text: &str,
    position: Point,
    text_size: f32,
    color: iced::Color,
    align_x: Alignment,
    align_y: Alignment,
) {
    frame.fill_text(canvas::Text {
        content: text.to_string(),
        position,
        size: iced::Pixels(text_size),
        color,
        align_x: align_x.into(),
        align_y: align_y.into(),
        font: style::AZERET_MONO,
        ..canvas::Text::default()
    });
}

fn draw_crosshair_tooltip(
    data: &PlotData<KlineDataPoint>,
    ticker_info: &TickerInfo,
    frame: &mut canvas::Frame,
    palette: &Palette,
    basis: Basis,
    at_interval: Option<u64>,
    visible_range: (u64, u64),
    card_x: f32,
    max_width: f32,
) {
    let (visible_earliest, visible_latest) = visible_range;

    let kline_opt = match (data, at_interval) {
        (PlotData::TimeBased(timeseries), Some(at_interval)) => {
            let in_visible = at_interval >= visible_earliest && at_interval <= visible_latest;

            timeseries
                .datapoints
                .get(&UnixMs::new(at_interval))
                .map(|dp| &dp.kline)
                .or_else(|| {
                    if in_visible {
                        let search_end = at_interval.min(visible_latest);
                        timeseries
                            .datapoints
                            .range(UnixMs::new(visible_earliest)..=UnixMs::new(search_end))
                            .next_back()
                            .map(|(_, dp)| &dp.kline)
                    } else {
                        None
                    }
                })
                .or_else(|| {
                    let right_of_latest = match basis {
                        Basis::Time(_) => at_interval > visible_latest,
                        Basis::Tick(_) => at_interval < visible_earliest,
                    };

                    if right_of_latest {
                        timeseries
                            .datapoints
                            .range(UnixMs::new(visible_earliest)..=UnixMs::new(visible_latest))
                            .next_back()
                            .map(|(_, dp)| &dp.kline)
                    } else {
                        None
                    }
                })
                .or_else(|| {
                    let (last_time, dp) = timeseries.datapoints.last_key_value()?;
                    (at_interval > last_time.as_u64()).then_some(&dp.kline)
                })
        }
        (PlotData::TickBased(tick_aggr), Some(at_interval)) => {
            let kline_at = |interval: u64| {
                let index = (interval / u64::from(tick_aggr.interval.0)) as usize;
                (index < tick_aggr.datapoints.len())
                    .then(|| &tick_aggr.datapoints[tick_aggr.datapoints.len() - 1 - index].kline)
            };

            let in_visible = at_interval >= visible_earliest && at_interval <= visible_latest;

            kline_at(at_interval).or_else(|| {
                let right_of_latest = match basis {
                    Basis::Time(_) => at_interval > visible_latest,
                    Basis::Tick(_) => at_interval < visible_earliest,
                };

                if in_visible || right_of_latest {
                    kline_at(visible_earliest)
                } else {
                    None
                }
            })
        }
        (PlotData::TimeBased(timeseries), None) => timeseries
            .datapoints
            .last_key_value()
            .map(|(_, dp)| &dp.kline),
        (PlotData::TickBased(tick_aggr), None) => tick_aggr.datapoints.last().map(|dp| &dp.kline),
    };

    if let Some(kline) = kline_opt {
        let precision = ticker_info.min_ticksize;
        let decimals = (-precision.power).max(0) as usize;
        let open = kline.open.to_f64();
        let close = kline.close.to_f64();
        let change = close - open;
        let change_pct = if open != 0.0 {
            change / open * 100.0
        } else {
            0.0
        };
        let change_color = if change >= 0.0 {
            palette.success.base.color
        } else {
            palette.danger.base.color
        };
        let label_color = palette.background.base.text;
        let value_color = palette.background.base.text;

        let open_text = kline.open.to_string(precision);
        let high_text = kline.high.to_string(precision);
        let low_text = kline.low.to_string(precision);
        let close_text = kline.close.to_string(precision);
        let volume_text = abbr_large_numbers(kline.volume.total().to_f64());
        let delta_text = format_signed_change(change, change_pct, decimals);

        let segments: [(&str, Color); 11] = [
            ("O", label_color),
            (open_text.as_str(), value_color),
            ("H", label_color),
            (high_text.as_str(), value_color),
            ("L", label_color),
            (low_text.as_str(), value_color),
            ("C", label_color),
            (close_text.as_str(), value_color),
            ("V", label_color),
            (volume_text.as_str(), value_color),
            (delta_text.as_str(), change_color),
        ];

        const CARD_Y: f32 = 8.0;
        const PADDING_X: f32 = 8.0;
        const PADDING_Y: f32 = 5.0;
        const LABEL_VALUE_GAP: f32 = 3.0;
        const PAIR_GAP: f32 = 8.0;
        const CARD_MARGIN: f32 = 2.0;
        const ELLIPSIS: &str = "...";

        let text_size = TEXT_SIZE;
        let char_width = mono_char_width(text_size);
        let gap_before = |index: usize| -> f32 {
            if index == 0 {
                0.0
            } else if (index - 1).is_multiple_of(2) {
                LABEL_VALUE_GAP
            } else {
                PAIR_GAP
            }
        };
        let segments_width = |segments: &[(&str, Color)]| -> f32 {
            segments
                .iter()
                .enumerate()
                .map(|(index, (text, _))| gap_before(index) + mono_text_width(text, char_width))
                .sum()
        };
        let max_card_width = (max_width - card_x - CARD_MARGIN).max(0.0);
        let max_content_width = (max_card_width - PADDING_X * 2.0).max(0.0);
        let mut fitted: Vec<(&str, Color)> = segments.to_vec();
        if segments_width(&fitted) > max_content_width {
            fitted.clear();
            let ellipsis_width = mono_text_width(ELLIPSIS, char_width);
            let mut used = 0.0;
            for (index, (text, seg_color)) in segments.iter().enumerate() {
                let gap = gap_before(index);
                let segment_width = mono_text_width(text, char_width);
                let reserve = gap_before(fitted.len() + 1) + ellipsis_width;
                if used + gap + segment_width + reserve > max_content_width {
                    break;
                }
                used += gap + segment_width;
                fitted.push((*text, *seg_color));
            }
            let trailing_gap = gap_before(fitted.len());
            if used + trailing_gap + ellipsis_width <= max_content_width {
                fitted.push((ELLIPSIS, label_color));
            }
        }
        let content_width = segments_width(&fitted);
        let card_width = (content_width + PADDING_X * 2.0).min(max_card_width);
        let card_rect = Rectangle::new(
            Point::new(card_x, CARD_Y),
            Size::new(card_width, text_size + PADDING_Y * 2.0),
        );
        draw_tooltip_card(frame, card_rect, palette);

        let mut x = card_rect.x + PADDING_X;
        for (index, (text, seg_color)) in fitted.iter().enumerate() {
            if index > 0 {
                x += gap_before(index);
            }
            frame.fill_text(canvas::Text {
                content: (*text).to_string(),
                position: Point::new(x, card_rect.y + PADDING_Y),
                size: iced::Pixels(text_size),
                color: *seg_color,
                font: style::AZERET_MONO,
                ..canvas::Text::default()
            });
            x += mono_text_width(text, char_width);
        }
    }
}

fn mono_char_width(text_size: f32) -> f32 {
    text_size * 0.62
}

fn mono_text_width(text: &str, char_width: f32) -> f32 {
    text.len() as f32 * char_width
}

fn draw_tooltip_card(frame: &mut canvas::Frame, rect: Rectangle, palette: &Palette) {
    const BORDER_WIDTH: f32 = 1.0;

    frame.fill_rectangle(
        rect.position(),
        rect.size(),
        palette.background.base.color.scale_alpha(0.92),
    );
    let border_color = palette
        .background
        .strong
        .color
        .scale_alpha(if palette.is_dark { 0.9 } else { 0.75 });
    frame.fill_rectangle(
        rect.position(),
        Size::new(rect.width, BORDER_WIDTH),
        border_color,
    );
    frame.fill_rectangle(
        Point::new(rect.x, rect.y + rect.height - BORDER_WIDTH),
        Size::new(rect.width, BORDER_WIDTH),
        border_color,
    );
    frame.fill_rectangle(
        rect.position(),
        Size::new(BORDER_WIDTH, rect.height),
        border_color,
    );
    frame.fill_rectangle(
        Point::new(rect.x + rect.width - BORDER_WIDTH, rect.y),
        Size::new(BORDER_WIDTH, rect.height),
        border_color,
    );
}

fn format_signed_change(change: f64, change_pct: f64, precision: usize) -> String {
    format!(
        "Δ {change:+.precision$} ({change_pct:+.2}%)",
        precision = precision
    )
}

#[cfg(test)]
mod tests {
    use super::{
        MIN_CANDLE_BODY_HEIGHT, candle_body_span, candle_border_color, format_signed_change,
        grid_step,
    };
    use data::config::theme::relative_luminance;
    use iced::{Color, Theme};

    #[test]
    fn candle_body_span_keeps_doji_visible() {
        let (top, height) = candle_body_span(100.0, 100.0);
        assert_eq!(height, MIN_CANDLE_BODY_HEIGHT);
        assert_eq!(top, 100.0 - MIN_CANDLE_BODY_HEIGHT / 2.0);

        let (top, height) = candle_body_span(120.0, 100.0);
        assert_eq!(top, 100.0);
        assert_eq!(height, 20.0);
    }

    #[test]
    fn candle_border_is_brighter_on_dark_theme_and_darker_on_light() {
        let body = Color::from_rgb(0.18, 0.62, 0.45);
        let dark_border = candle_border_color(body, Theme::Dark.palette());
        let light_border = candle_border_color(body, Theme::Light.palette());

        assert!(relative_luminance(dark_border) > relative_luminance(body));
        assert!(relative_luminance(light_border) < relative_luminance(body));
        assert_ne!(dark_border, body);
    }

    #[test]
    fn signed_change_string_includes_explicit_sign() {
        assert_eq!(format_signed_change(1.5, 1.5, 2), "Δ +1.50 (+1.50%)");
        assert_eq!(format_signed_change(-0.25, -0.5, 2), "Δ -0.25 (-0.50%)");
    }

    #[test]
    fn grid_step_keeps_hairlines_spaced_on_screen() {
        assert_eq!(grid_step(10.0, 1.0, 28.0), 30.0);
        let step = grid_step(10.0, 2.0, 28.0);
        assert_eq!(step, 20.0);
        assert!(step * 2.0 >= 28.0);
        assert_eq!(grid_step(0.0, 1.0, 28.0), 0.0);
    }
}
