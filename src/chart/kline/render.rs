use super::KlineChart;
use super::drawing;
use super::overlay::{self, ChartMapping, OverlayViewport, bubbles::volume_bubble_effective_range};
use crate::chart::{Basis, Chart, Interaction, Message, PlotData, TEXT_SIZE, ViewState};
use crate::style;
use data::chart::KlineChartKind;
use data::chart::indicator::KlineIndicator;
use data::chart::kline::{
    BubbleVolumeSummary, ClusterKind, FootprintStudy, FootprintSummary, KlineDataPoint,
    KlineTrades, NPoc, PointOfControl,
};
use data::config::theme::{composite_color, contrast_ratio, mix_color};
use data::util::abbr_large_numbers;
use exchange::unit::{Price, PriceStep, Qty};
use exchange::{Kline, TickerInfo, UnixMs};
use iced::theme::Palette;
use iced::widget::canvas::{self, Event, Geometry, Path, Stroke};
use iced::{Alignment, Color, Point, Rectangle, Renderer, Size, Theme, Vector, mouse};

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
        let drawings = self.draw_drawings(renderer, theme, bounds);

        vec![klines, crosshair, drawings]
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

        let text_size = cell_layout.text_size(chart.scaling);
        let show_text = cell_layout.should_show_text(chart.scaling);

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
                    text_size,
                    self.tick_size(),
                    show_text,
                    self.visual_config.show_footprint_summary,
                    imbalance,
                    kline,
                    trades,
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
            let ohlc_card_x = if matches!(self.kind, KlineChartKind::Candles)
                && self.drawings.toolbar_position.x < 60.0
                && self.drawings.toolbar_position.y < 48.0
            {
                52.0
            } else {
                8.0
            };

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

fn imbalance_study(studies: &[FootprintStudy]) -> Option<(usize, Option<usize>, bool)> {
    studies.iter().find_map(|study| {
        if let FootprintStudy::Imbalance {
            threshold,
            color_scale,
            ignore_zeros,
        } = study
        {
            Some((*threshold, *color_scale, *ignore_zeros))
        } else {
            None
        }
    })
}

fn draw_footprint_kline(
    frame: &mut canvas::Frame,
    price_to_y: impl Fn(Price) -> f32,
    x_position: f32,
    candle_width: f32,
    kline: &Kline,
    palette: &Palette,
) {
    let y_open = price_to_y(kline.open);
    let y_high = price_to_y(kline.high);
    let y_low = price_to_y(kline.low);
    let y_close = price_to_y(kline.close);

    let body_color = if kline.close >= kline.open {
        palette.success.weak.color
    } else {
        palette.danger.weak.color
    };
    frame.fill_rectangle(
        Point::new(x_position - (candle_width / 8.0), y_open.min(y_close)),
        Size::new(candle_width / 4.0, (y_open - y_close).abs()),
        body_color,
    );

    let wick_color = if kline.close >= kline.open {
        palette.success.weak.color
    } else {
        palette.danger.weak.color
    };
    let marker_line = Stroke::with_color(
        Stroke {
            width: 1.0,
            ..Default::default()
        },
        wick_color.scale_alpha(0.6),
    );
    frame.stroke(
        &Path::line(
            Point::new(x_position, y_high),
            Point::new(x_position, y_low),
        ),
        marker_line,
    );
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
const GRID_LINE_ALPHA_DARK: f32 = 0.30;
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

fn draw_all_npocs(
    data_source: &PlotData<KlineDataPoint>,
    frame: &mut canvas::Frame,
    price_to_y: impl Fn(Price) -> f32,
    interval_to_x: impl Fn(u64) -> f32,
    layout: &FootprintCellLayout<'_>,
    studies: &[FootprintStudy],
    visible_earliest: u64,
    visible_latest: u64,
    imb_study_on: bool,
) {
    let Some(lookback) = studies.iter().find_map(|study| {
        if let FootprintStudy::NPoC { lookback } = study {
            Some(*lookback)
        } else {
            None
        }
    }) else {
        return;
    };

    let (filled_color, naked_color) = (
        layout
            .pal
            .warning
            .base
            .color
            .scale_alpha(if layout.pal.is_dark { 0.42 } else { 0.58 }),
        layout.pal.warning.strong.color,
    );

    let line_height = layout.cell_h.min(1.0);

    let bar_width_factor: f32 = 0.9;
    let inset = (layout.cell_w * (1.0 - bar_width_factor)) / 2.0;

    let candle_lane_factor: f32 = match layout.cluster {
        ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => 0.25,
        ClusterKind::BidAsk | ClusterKind::Table => 1.0,
    };

    let start_x_for = |cell_center_x: f32| -> f32 {
        match layout.cluster {
            ClusterKind::Table => cell_center_x + (layout.cell_w / 2.0) - inset,
            ClusterKind::BidAsk => {
                cell_center_x + (layout.candle_w / 2.0) + layout.gaps.candle_to_cluster
            }
            ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => {
                let content_left = (cell_center_x - (layout.cell_w / 2.0)) + inset;
                let candle_lane_left = content_left
                    + if imb_study_on {
                        layout.candle_w + layout.gaps.marker_to_candle
                    } else {
                        0.0
                    };
                candle_lane_left
                    + layout.candle_w * candle_lane_factor
                    + layout.gaps.candle_to_cluster
            }
        }
    };

    let wick_x_for = |cell_center_x: f32| -> f32 {
        match layout.cluster {
            ClusterKind::BidAsk | ClusterKind::Table => cell_center_x,
            ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => {
                let content_left = (cell_center_x - (layout.cell_w / 2.0)) + inset;
                let candle_lane_left = content_left
                    + if imb_study_on {
                        layout.candle_w + layout.gaps.marker_to_candle
                    } else {
                        0.0
                    };
                candle_lane_left + (layout.candle_w * candle_lane_factor) / 2.0
                    - (layout.gaps.candle_to_cluster * 0.5)
            }
        }
    };

    let end_x_for = |cell_center_x: f32| -> f32 {
        match layout.cluster {
            ClusterKind::Table => {
                let content_left = cell_center_x - (layout.cell_w / 2.0) + inset;
                let content_right = cell_center_x + (layout.cell_w / 2.0) - inset;
                let table_layout = TableLayout::new(
                    content_left,
                    content_right,
                    layout.candle_w,
                    layout.gaps,
                    imb_study_on,
                );
                table_layout.table_left
            }
            ClusterKind::BidAsk => {
                cell_center_x - (layout.candle_w / 2.0) - layout.gaps.candle_to_cluster
            }
            ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => wick_x_for(cell_center_x),
        }
    };

    let rightmost_cell_center_x = {
        let earliest_x = interval_to_x(visible_earliest);
        let latest_x = interval_to_x(visible_latest);
        if earliest_x > latest_x {
            earliest_x
        } else {
            latest_x
        }
    };

    let mut draw_the_line = |interval: u64, poc: &PointOfControl| {
        let start_x = start_x_for(interval_to_x(interval));

        let (line_width, color) = match poc.status {
            NPoc::Naked => {
                let end_x = end_x_for(rightmost_cell_center_x);
                let line_width = end_x - start_x;
                if line_width.abs() <= layout.cell_w {
                    return;
                }
                (line_width, naked_color)
            }
            NPoc::Filled { at } => {
                let end_x = end_x_for(interval_to_x(at));
                let line_width = end_x - start_x;
                if line_width.abs() <= layout.cell_w {
                    return;
                }
                (line_width, filled_color)
            }
            _ => return,
        };

        frame.fill_rectangle(
            Point::new(start_x, price_to_y(poc.price) - line_height / 2.0),
            Size::new(line_width, line_height),
            color,
        );
    };

    match data_source {
        PlotData::TickBased(tick_aggr) => {
            tick_aggr
                .datapoints
                .iter()
                .rev()
                .enumerate()
                .take(lookback)
                .filter_map(|(index, dp)| dp.footprint.poc.as_ref().map(|poc| (index as u64, poc)))
                .for_each(|(interval, poc)| draw_the_line(interval, poc));
        }
        PlotData::TimeBased(timeseries) => {
            timeseries
                .datapoints
                .iter()
                .rev()
                .take(lookback)
                .filter_map(|(timestamp, dp)| {
                    dp.footprint
                        .poc
                        .as_ref()
                        .map(|poc| (timestamp.as_u64(), poc))
                })
                .for_each(|(interval, poc)| draw_the_line(interval, poc));
        }
    }
}

/// Horizontal bounds of the drawable content inside one footprint cell.
#[derive(Clone, Copy)]
struct CellContentArea {
    x_position: f32,
    left: f32,
    right: f32,
}

impl CellContentArea {
    fn new(x_position: f32, layout: &FootprintCellLayout<'_>) -> Self {
        let bar_width_factor: f32 = 0.9;
        let inset = (layout.cell_w * (1.0 - bar_width_factor)) / 2.0;

        let cell_left = x_position - (layout.cell_w / 2.0);
        Self {
            x_position,
            left: cell_left + inset,
            right: x_position + (layout.cell_w / 2.0) - inset,
        }
    }
}

/// Shared style and geometry for one footprint cluster cell.
struct ClusterCellContext<'a, 'pal, 'y, Y: Fn(Price) -> f32> {
    price_to_y: &'y Y,
    layout: &'a FootprintCellLayout<'pal>,
    max_cluster_qty: f64,
    text_size: f32,
    step: PriceStep,
    show_text: bool,
    imbalance: Option<(usize, Option<usize>, bool)>,
    text_color: Color,
    area: CellContentArea,
}

impl<Y: Fn(Price) -> f32> ClusterCellContext<'_, '_, '_, Y> {
    fn draw_profile(&self, frame: &mut canvas::Frame, kline: &Kline, footprint: &KlineTrades) {
        let layout = self.layout;
        let area = ProfileArea::new(
            self.area.left,
            self.area.right,
            layout.candle_w,
            layout.gaps,
            self.imbalance.is_some(),
        );
        let bar_alpha = footprint_bar_alpha(self.show_text);

        for (price, group) in &footprint.trades {
            let buy_qty = group.buy_qty.to_f64();
            let sell_qty = group.sell_qty.to_f64();
            let y = (self.price_to_y)(*price);

            match layout.cluster {
                ClusterKind::VolumeProfile => {
                    crate::chart::draw_volume_bar(
                        frame,
                        area.bars_left,
                        y,
                        buy_qty,
                        sell_qty,
                        self.max_cluster_qty,
                        area.bars_width,
                        layout.cell_h,
                        layout.pal.success.base.color,
                        layout.pal.danger.base.color,
                        bar_alpha,
                        true,
                    );

                    if self.show_text {
                        draw_cluster_text(
                            frame,
                            &abbr_large_numbers(f64::from(group.total_qty())),
                            Point::new(area.bars_left, y),
                            self.text_size,
                            self.text_color,
                            Alignment::Start,
                            Alignment::Center,
                        );
                    }
                }
                ClusterKind::DeltaProfile => {
                    let delta = group.delta_qty().to_f64();
                    if self.show_text {
                        draw_cluster_text(
                            frame,
                            &abbr_large_numbers(delta),
                            Point::new(area.bars_left, y),
                            self.text_size,
                            self.text_color,
                            Alignment::Start,
                            Alignment::Center,
                        );
                    }

                    let bar_width = (delta.abs() / self.max_cluster_qty) as f32 * area.bars_width;
                    if bar_width > 0.0 {
                        let color = if delta >= 0.0 {
                            layout.pal.success.base.color.scale_alpha(bar_alpha)
                        } else {
                            layout.pal.danger.base.color.scale_alpha(bar_alpha)
                        };
                        frame.fill_rectangle(
                            Point::new(area.bars_left, y - (layout.cell_h / 2.0)),
                            Size::new(bar_width, layout.cell_h),
                            color,
                        );
                    }
                }
                _ => {}
            }

            if let Some((threshold, color_scale, ignore_zeros)) = self.imbalance {
                let higher_price = price.add_steps(1, self.step);

                let rect_w = ((area.imb_marker_width - 1.0) / 2.0).max(1.0);
                let buyside_x = area.imb_marker_left + area.imb_marker_width - rect_w;
                let sellside_x =
                    area.imb_marker_left + area.imb_marker_width - (2.0 * rect_w) - 1.0;

                draw_imbalance_markers(
                    frame,
                    self.price_to_y,
                    footprint,
                    *price,
                    sell_qty,
                    higher_price,
                    threshold,
                    color_scale,
                    ignore_zeros,
                    layout.cell_h,
                    layout.pal,
                    buyside_x,
                    sellside_x,
                    rect_w,
                );
            }
        }

        draw_footprint_kline(
            frame,
            self.price_to_y,
            area.candle_center_x,
            layout.candle_w,
            kline,
            layout.pal,
        );
    }

    fn draw_table(
        &self,
        frame: &mut canvas::Frame,
        kline: &Kline,
        footprint: &KlineTrades,
    ) -> TableLayout {
        let layout = self.layout;
        let tl = TableLayout::new(
            self.area.left,
            self.area.right,
            layout.candle_w,
            layout.gaps,
            self.imbalance.is_some(),
        );
        let area = TableArea::new(
            frame,
            self.price_to_y,
            &tl,
            layout.candle_w,
            kline,
            layout.pal,
        );
        let table_width = area.width();
        let half_width = table_width / 2.0;
        let cell_border = 1.0;
        let grid_color = Color::BLACK.scale_alpha(if layout.pal.is_dark { 0.65 } else { 0.30 });
        let bottom_row_price = footprint.trades.keys().next().copied();
        for (price, group) in &footprint.trades {
            let buy_qty = group.buy_qty.to_f64();
            let sell_qty = group.sell_qty.to_f64();
            let y = (self.price_to_y)(*price);
            let row_top = y - (layout.cell_h / 2.0);

            frame.fill_rectangle(
                Point::new(area.table_left, row_top),
                Size::new(half_width, layout.cell_h),
                ImbalanceSide::Sell.volume_bg_color(sell_qty, self.max_cluster_qty, layout.pal),
            );
            frame.fill_rectangle(
                Point::new(area.table_left + half_width, row_top),
                Size::new(half_width, layout.cell_h),
                ImbalanceSide::Buy.volume_bg_color(buy_qty, self.max_cluster_qty, layout.pal),
            );
            let sell_text_color = ImbalanceSide::Sell.volume_text_color(
                sell_qty,
                self.max_cluster_qty,
                self.text_color,
                layout.pal,
            );
            let buy_text_color = ImbalanceSide::Buy.volume_text_color(
                buy_qty,
                self.max_cluster_qty,
                self.text_color,
                layout.pal,
            );

            if let Some((threshold, color_scale, ignore_zeros)) = self.imbalance {
                if let Some(alpha) = ImbalanceSide::Sell.color_alpha(
                    footprint,
                    *price,
                    sell_qty,
                    self.step,
                    threshold,
                    color_scale,
                    ignore_zeros,
                ) {
                    ImbalanceSide::Sell.draw_table_marker(
                        frame,
                        layout.pal,
                        alpha,
                        sell_qty,
                        self.max_cluster_qty,
                        Rectangle::new(
                            Point::new(area.table_left, row_top),
                            Size::new(half_width, layout.cell_h),
                        ),
                    );
                }

                if let Some(alpha) = ImbalanceSide::Buy.color_alpha(
                    footprint,
                    *price,
                    buy_qty,
                    self.step,
                    threshold,
                    color_scale,
                    ignore_zeros,
                ) {
                    ImbalanceSide::Buy.draw_table_marker(
                        frame,
                        layout.pal,
                        alpha,
                        buy_qty,
                        self.max_cluster_qty,
                        Rectangle::new(
                            Point::new(area.table_left + half_width, row_top),
                            Size::new(half_width, layout.cell_h),
                        ),
                    );
                }
            }

            frame.fill_rectangle(
                Point::new(area.table_left, row_top),
                Size::new(table_width, cell_border),
                grid_color,
            );
            if bottom_row_price == Some(*price) {
                frame.fill_rectangle(
                    Point::new(area.table_left, row_top + layout.cell_h - cell_border),
                    Size::new(table_width, cell_border),
                    grid_color,
                );
            }
            frame.fill_rectangle(
                Point::new(area.table_left, row_top),
                Size::new(cell_border, layout.cell_h),
                grid_color,
            );
            frame.fill_rectangle(
                Point::new(area.table_left + half_width, row_top),
                Size::new(cell_border, layout.cell_h),
                grid_color,
            );
            frame.fill_rectangle(
                Point::new(area.table_right - cell_border, row_top),
                Size::new(cell_border, layout.cell_h),
                grid_color,
            );

            if footprint
                .poc
                .as_ref()
                .is_some_and(|poc| poc.price == *price)
            {
                let poc_outline = layout.pal.warning.base.color.scale_alpha(0.85);
                let outline_height = layout.cell_h.clamp(0.5, 1.0);
                frame.fill_rectangle(
                    Point::new(area.table_left, row_top),
                    Size::new(table_width, outline_height),
                    poc_outline,
                );
                frame.fill_rectangle(
                    Point::new(area.table_left, row_top + layout.cell_h - outline_height),
                    Size::new(table_width, outline_height),
                    poc_outline,
                );
            }

            if self.show_text {
                draw_cluster_text(
                    frame,
                    &abbr_large_numbers(sell_qty),
                    Point::new(area.table_left + half_width - 3.0, y),
                    self.text_size,
                    sell_text_color,
                    Alignment::End,
                    Alignment::Center,
                );
                draw_cluster_text(
                    frame,
                    &abbr_large_numbers(buy_qty),
                    Point::new(area.table_left + half_width + 3.0, y),
                    self.text_size,
                    buy_text_color,
                    Alignment::Start,
                    Alignment::Center,
                );
            }
        }
        tl
    }

    fn draw_bid_ask(&self, frame: &mut canvas::Frame, kline: &Kline, footprint: &KlineTrades) {
        let layout = self.layout;
        let area = BidAskArea::new(
            self.area.x_position,
            self.area.left,
            self.area.right,
            layout.candle_w,
            layout.gaps,
        );

        let bar_alpha = footprint_bar_alpha(self.show_text);

        let imb_marker_reserve = if self.imbalance.is_some() {
            ((area.imb_marker_width - 1.0) / 2.0).max(1.0)
        } else {
            0.0
        };

        let right_max_x =
            area.bid_area_right - imb_marker_reserve - (2.0 * layout.gaps.marker_to_bars);
        let right_area_width = (right_max_x - area.bid_area_left).max(0.0);

        let left_min_x =
            area.ask_area_left + imb_marker_reserve + (2.0 * layout.gaps.marker_to_bars);
        let left_area_width = (area.ask_area_right - left_min_x).max(0.0);

        for (price, group) in &footprint.trades {
            let buy_qty = group.buy_qty.to_f64();
            let sell_qty = group.sell_qty.to_f64();
            let y = (self.price_to_y)(*price);

            if buy_qty > 0.0 && right_area_width > 0.0 {
                if self.show_text {
                    draw_cluster_text(
                        frame,
                        &abbr_large_numbers(buy_qty),
                        Point::new(area.bid_area_left, y),
                        self.text_size,
                        self.text_color,
                        Alignment::Start,
                        Alignment::Center,
                    );
                }

                let bar_width = (buy_qty / self.max_cluster_qty) as f32 * right_area_width;
                if bar_width > 0.0 {
                    frame.fill_rectangle(
                        Point::new(area.bid_area_left, y - (layout.cell_h / 2.0)),
                        Size::new(bar_width, layout.cell_h),
                        layout.pal.success.base.color.scale_alpha(bar_alpha),
                    );
                }
            }
            if sell_qty > 0.0 && left_area_width > 0.0 {
                if self.show_text {
                    draw_cluster_text(
                        frame,
                        &abbr_large_numbers(sell_qty),
                        Point::new(area.ask_area_right, y),
                        self.text_size,
                        self.text_color,
                        Alignment::End,
                        Alignment::Center,
                    );
                }

                let bar_width = (sell_qty / self.max_cluster_qty) as f32 * left_area_width;
                if bar_width > 0.0 {
                    frame.fill_rectangle(
                        Point::new(area.ask_area_right, y - (layout.cell_h / 2.0)),
                        Size::new(-bar_width, layout.cell_h),
                        layout.pal.danger.base.color.scale_alpha(bar_alpha),
                    );
                }
            }

            if let Some((threshold, color_scale, ignore_zeros)) = self.imbalance
                && area.imb_marker_width > 0.0
            {
                let higher_price = price.add_steps(1, self.step);

                let rect_width = ((area.imb_marker_width - 1.0) / 2.0).max(1.0);

                let buyside_x = area.bid_area_right - rect_width - layout.gaps.marker_to_bars;
                let sellside_x = area.ask_area_left + layout.gaps.marker_to_bars;

                draw_imbalance_markers(
                    frame,
                    self.price_to_y,
                    footprint,
                    *price,
                    sell_qty,
                    higher_price,
                    threshold,
                    color_scale,
                    ignore_zeros,
                    layout.cell_h,
                    layout.pal,
                    buyside_x,
                    sellside_x,
                    rect_width,
                );
            }
        }

        draw_footprint_kline(
            frame,
            self.price_to_y,
            area.candle_center_x,
            layout.candle_w,
            kline,
            layout.pal,
        );
    }
}

fn draw_clusters(
    frame: &mut canvas::Frame,
    price_to_y: impl Fn(Price) -> f32,
    x_position: f32,
    layout: &FootprintCellLayout<'_>,
    scaling: f32,
    max_cluster_qty: f64,
    text_size: f32,
    step: PriceStep,
    show_text: bool,
    show_summary: bool,
    imbalance: Option<(usize, Option<usize>, bool)>,
    kline: &Kline,
    footprint: &KlineTrades,
) {
    let text_color = layout.pal.background.weakest.text;
    let area = CellContentArea::new(x_position, layout);
    let cell = ClusterCellContext {
        price_to_y: &price_to_y,
        layout,
        max_cluster_qty,
        text_size,
        step,
        show_text,
        imbalance,
        text_color,
        area,
    };

    let table_layout = match layout.cluster {
        ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => {
            cell.draw_profile(frame, kline, footprint);
            None
        }
        ClusterKind::Table => Some(cell.draw_table(frame, kline, footprint)),
        ClusterKind::BidAsk => {
            cell.draw_bid_ask(frame, kline, footprint);
            None
        }
    };

    if show_summary {
        draw_footprint_summary(
            frame,
            &price_to_y,
            layout,
            scaling,
            x_position,
            kline,
            footprint,
            imbalance.is_some(),
            table_layout.as_ref(),
        );
    }
}

fn draw_footprint_summary(
    frame: &mut canvas::Frame,
    price_to_y: &impl Fn(Price) -> f32,
    layout: &FootprintCellLayout<'_>,
    scaling: f32,
    x_position: f32,
    kline: &Kline,
    footprint: &KlineTrades,
    has_imbalance: bool,
    table_layout: Option<&TableLayout>,
) {
    let Some(summary) = FootprintSummary::from_trades(footprint) else {
        return;
    };

    let summary_layout = FootprintSummaryLayout::new(layout.cell_h, scaling);

    let summary_x = match layout.cluster {
        ClusterKind::Table => {
            let tl = table_layout.expect("TableLayout must be set for Table cluster");
            (tl.table_left + tl.table_right) / 2.0
        }
        ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => {
            let content = CellContentArea::new(x_position, layout);
            let area = ProfileArea::new(
                content.left,
                content.right,
                layout.candle_w,
                layout.gaps,
                has_imbalance,
            );
            area.bars_left + area.bars_width / 2.0
        }
        ClusterKind::BidAsk => x_position,
    };

    let lowest_trade_price = footprint.trades.keys().min();

    let summary_y = match lowest_trade_price {
        Some(p) => price_to_y(*p) + layout.cell_h / 2.0 + summary_layout.gap,
        None => price_to_y(kline.low) + layout.cell_h / 2.0 + summary_layout.gap,
    };

    draw_cluster_text(
        frame,
        &format!("V: {}", abbr_large_numbers(summary.total.to_f64())),
        Point::new(summary_x, summary_y),
        summary_layout.text_size,
        layout.pal.background.weakest.text,
        Alignment::Center,
        Alignment::Start,
    );

    let delta_color = if summary.delta >= Qty::ZERO {
        layout.pal.success.base.color
    } else {
        layout.pal.danger.base.color
    };

    draw_cluster_text(
        frame,
        &format_footprint_delta(summary.delta.to_f64()),
        Point::new(
            summary_x,
            summary_y + summary_layout.text_size + summary_layout.line_gap,
        ),
        summary_layout.text_size,
        delta_color,
        Alignment::Center,
        Alignment::Start,
    );
}

fn draw_imbalance_markers(
    frame: &mut canvas::Frame,
    price_to_y: &impl Fn(Price) -> f32,
    footprint: &KlineTrades,
    price: Price,
    sell_qty: f64,
    higher_price: Price,
    threshold: usize,
    color_scale: Option<usize>,
    ignore_zeros: bool,
    cell_height: f32,
    palette: &Palette,
    buyside_x: f32,
    sellside_x: f32,
    rect_width: f32,
) {
    if ignore_zeros && sell_qty <= 0.0 {
        return;
    }

    if let Some(group) = footprint.trades.get(&higher_price) {
        let diagonal_buy_qty = group.buy_qty.to_f64();

        if ignore_zeros && diagonal_buy_qty <= 0.0 {
            return;
        }

        let rect_height = cell_height / 2.0;

        let alpha_from_ratio = |ratio: f64| -> f32 {
            if let Some(scale) = color_scale {
                let divisor = (scale as f64 / 10.0) - 1.0;
                (0.2 + 0.8 * ((ratio - 1.0) / divisor).min(1.0)).min(1.0) as f32
            } else {
                1.0
            }
        };

        if diagonal_buy_qty >= sell_qty {
            let required_qty = sell_qty * (100 + threshold) as f64 / 100.0;
            if diagonal_buy_qty > required_qty {
                let ratio = diagonal_buy_qty / required_qty;
                let alpha = alpha_from_ratio(ratio);

                let y = price_to_y(higher_price);
                frame.fill_rectangle(
                    Point::new(buyside_x, y - (rect_height / 2.0)),
                    Size::new(rect_width, rect_height),
                    ImbalanceSide::Buy.marker_bg_color(palette, alpha),
                );
            }
        } else {
            let required_qty = diagonal_buy_qty * (100 + threshold) as f64 / 100.0;
            if sell_qty > required_qty {
                let ratio = sell_qty / required_qty;
                let alpha = alpha_from_ratio(ratio);

                let y = price_to_y(price);
                frame.fill_rectangle(
                    Point::new(sellside_x, y - (rect_height / 2.0)),
                    Size::new(rect_width, rect_height),
                    ImbalanceSide::Sell.marker_bg_color(palette, alpha),
                );
            }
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

fn format_footprint_delta(delta: f64) -> String {
    let sign = if delta < 0.0 { "-" } else { "+" };
    format!("Δ: {sign}{}", abbr_large_numbers(delta.abs()))
}

fn format_signed_change(change: f64, change_pct: f64, precision: usize) -> String {
    format!(
        "Δ {change:+.precision$} ({change_pct:+.2}%)",
        precision = precision
    )
}

const FOOTPRINT_CELL_MIN_ALPHA: f32 = 0.03;
const FOOTPRINT_CELL_MAX_ALPHA: f32 = 0.52;
const FOOTPRINT_CELL_CURVE: f32 = 1.35;

fn footprint_cell_alpha(intensity: f32) -> f32 {
    let intensity = intensity.clamp(0.0, 1.0);
    FOOTPRINT_CELL_MIN_ALPHA
        + intensity.powf(FOOTPRINT_CELL_CURVE)
            * (FOOTPRINT_CELL_MAX_ALPHA - FOOTPRINT_CELL_MIN_ALPHA)
}

fn footprint_bar_alpha(show_text: bool) -> f32 {
    if show_text { 0.20 } else { 0.55 }
}

fn resolve_cell_text_color(cell_color: Color, default_color: Color, palette: &Palette) -> Color {
    let cell_background = composite_color(cell_color, palette.background.base.color);
    let inverted_color = palette.background.base.color;

    if contrast_ratio(cell_background, inverted_color)
        > contrast_ratio(cell_background, default_color)
    {
        inverted_color
    } else {
        default_color
    }
}

#[derive(Clone, Copy)]
enum ImbalanceSide {
    Buy,
    Sell,
}

impl ImbalanceSide {
    fn volume_bg_color(self, qty: f64, max_qty: f64, palette: &Palette) -> Color {
        let intensity = if max_qty > 0.0 {
            (qty / max_qty).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let alpha = footprint_cell_alpha(intensity);

        match self {
            ImbalanceSide::Buy => palette.success.base.color.scale_alpha(alpha),
            ImbalanceSide::Sell => palette.danger.base.color.scale_alpha(alpha),
        }
    }

    fn volume_text_color(
        self,
        qty: f64,
        max_qty: f64,
        default_color: Color,
        palette: &Palette,
    ) -> Color {
        let cell_color = self.volume_bg_color(qty, max_qty, palette);
        resolve_cell_text_color(cell_color, default_color, palette)
    }

    fn marker_bg_color(self, palette: &Palette, alpha: f32) -> Color {
        let accent = match self {
            ImbalanceSide::Buy => palette.success.strong.color,
            ImbalanceSide::Sell => palette.danger.strong.color,
        };
        let alpha = alpha.clamp(0.0, 1.0);

        if palette.is_dark {
            let tint = 0.28 + (alpha * 0.32);
            mix_color(accent, palette.background.strongest.color, tint)
        } else {
            let tint = 0.18 + (alpha * 0.24);
            mix_color(accent, palette.background.weak.color, tint)
        }
    }

    fn color_alpha(
        self,
        footprint: &KlineTrades,
        price: Price,
        qty: f64,
        step: PriceStep,
        threshold: usize,
        color_scale: Option<usize>,
        ignore_zeros: bool,
    ) -> Option<f32> {
        let diagonal_price = match self {
            ImbalanceSide::Buy => price.add_steps(-1, step),
            ImbalanceSide::Sell => price.add_steps(1, step),
        };
        let diagonal_qty = footprint
            .trades
            .get(&diagonal_price)
            .map(|group| match self {
                ImbalanceSide::Buy => group.sell_qty.to_f64(),
                ImbalanceSide::Sell => group.buy_qty.to_f64(),
            })
            .unwrap_or_default();

        if ignore_zeros && (qty <= 0.0 || diagonal_qty <= 0.0) {
            return None;
        }

        let required_qty = diagonal_qty * (100 + threshold) as f64 / 100.0;

        if required_qty <= 0.0 {
            return (qty > 0.0).then_some(1.0);
        }

        if qty <= required_qty {
            return None;
        }

        let ratio = qty / required_qty;
        Some(if let Some(scale) = color_scale {
            let divisor = (scale as f64 / 10.0) - 1.0;
            (0.2 + 0.8 * ((ratio - 1.0) / divisor).min(1.0)).min(1.0) as f32
        } else {
            1.0
        })
    }

    fn draw_table_marker(
        self,
        frame: &mut canvas::Frame,
        palette: &Palette,
        alpha: f32,
        qty: f64,
        max_qty: f64,
        cell: Rectangle,
    ) {
        if cell.height <= 0.0 {
            return;
        }

        let bar_width = 2.0;
        let inset = 1.0;

        let volume_intensity = if max_qty > 0.0 {
            (qty / max_qty).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let imbalance_strength = alpha.clamp(0.0, 1.0);
        let marker_alpha = 0.38 + (volume_intensity * 0.24) + (imbalance_strength * 0.38);
        let marker_alpha = marker_alpha.clamp(0.38, 1.0);

        let color = palette.warning.strong.color.scale_alpha(marker_alpha);

        let x = match self {
            ImbalanceSide::Sell => cell.x + inset,
            ImbalanceSide::Buy => cell.x + cell.width - inset - bar_width,
        };
        let max_height = (cell.height - inset * 2.0).max(1.0);

        frame.fill_rectangle(
            Point::new(x, cell.y + inset),
            Size::new(bar_width, max_height),
            color,
        );
    }
}

#[derive(Clone, Copy, Debug)]
struct ContentGaps {
    /// Space between imb. markers candle body
    marker_to_candle: f32,
    /// Space between candle body and clusters
    candle_to_cluster: f32,
    /// Inner space reserved between imb. markers and clusters (used for BidAsk)
    marker_to_bars: f32,
}

impl ContentGaps {
    fn from_view(candle_width: f32, scaling: f32) -> Self {
        let px = |p: f32| p / scaling;
        let base = (candle_width * 0.2).max(px(2.0));
        Self {
            marker_to_candle: base,
            candle_to_cluster: base,
            marker_to_bars: px(2.0),
        }
    }
}

/// Layout and style parameters shared across footprint cell draw functions.
struct FootprintCellLayout<'a> {
    cell_w: f32,
    cell_h: f32,
    candle_w: f32,
    pal: &'a Palette,
    cluster: ClusterKind,
    gaps: ContentGaps,
}

impl FootprintCellLayout<'_> {
    /// Compute the text size for cluster labels based on on-screen cell dimensions.
    fn text_size(&self, scaling: f32) -> f32 {
        let scale = scaling.max(f32::EPSILON);
        let screen_h = self.cell_h * scale;
        let screen_w = self.cell_w * scale;
        if matches!(self.cluster, ClusterKind::Table) {
            let from_height = (screen_h * 0.45).clamp(7.0, 10.0);
            let from_width = (screen_w * 0.12).clamp(7.0, 10.0);
            return from_height.min(from_width) / scale;
        }
        let from_height = screen_h.round().min(16.0) - 3.0;
        let from_width = (screen_w * 0.1).round().min(16.0) - 3.0;
        from_height.min(from_width)
    }

    /// Whether cluster text labels should be drawn given current zoom level.
    fn should_show_text(&self, scaling: f32) -> bool {
        const THRESHOLD: f32 = 8.0;
        let min_width = match self.cluster {
            ClusterKind::Table => 54.0,
            _ => self.cluster.min_footprint_width(),
        };
        self.cell_h * scaling > THRESHOLD && self.cell_w * scaling >= min_width
    }
}

struct ProfileArea {
    imb_marker_left: f32,
    imb_marker_width: f32,
    bars_left: f32,
    bars_width: f32,
    candle_center_x: f32,
}

impl ProfileArea {
    fn new(
        content_left: f32,
        content_right: f32,
        candle_width: f32,
        gaps: ContentGaps,
        has_imbalance: bool,
    ) -> Self {
        let candle_lane_left = if has_imbalance {
            content_left + candle_width + gaps.marker_to_candle
        } else {
            content_left
        };
        let candle_lane_width = candle_width * 0.25;

        let bars_left = candle_lane_left + candle_lane_width + gaps.candle_to_cluster;
        let bars_width = (content_right - bars_left).max(0.0);

        let candle_center_x = candle_lane_left + (candle_lane_width / 2.0);

        Self {
            imb_marker_left: content_left,
            imb_marker_width: if has_imbalance { candle_width } else { 0.0 },
            bars_left,
            bars_width,
            candle_center_x,
        }
    }
}

struct BidAskArea {
    bid_area_left: f32,
    bid_area_right: f32,
    ask_area_left: f32,
    ask_area_right: f32,
    candle_center_x: f32,
    imb_marker_width: f32,
}

impl BidAskArea {
    fn new(
        x_position: f32,
        content_left: f32,
        content_right: f32,
        candle_width: f32,
        spacing: ContentGaps,
    ) -> Self {
        let candle_body_width = candle_width * 0.25;

        let candle_left = x_position - (candle_body_width / 2.0);
        let candle_right = x_position + (candle_body_width / 2.0);

        let ask_area_right = candle_left - spacing.candle_to_cluster;
        let bid_area_left = candle_right + spacing.candle_to_cluster;

        Self {
            bid_area_left,
            bid_area_right: content_right,
            ask_area_left: content_left,
            ask_area_right,
            candle_center_x: x_position,
            imb_marker_width: candle_width,
        }
    }
}

struct TableLayout {
    table_left: f32,
    table_right: f32,
    candle_center_x: f32,
}

impl TableLayout {
    fn new(
        content_left: f32,
        content_right: f32,
        candle_width: f32,
        spacing: ContentGaps,
        has_imbalance: bool,
    ) -> Self {
        let (candle_center_x, table_left) = if has_imbalance {
            let ccx = content_left + candle_width / 2.0;
            let tl = (content_left + candle_width + spacing.candle_to_cluster).min(content_right);
            (ccx, tl)
        } else {
            let thin_candle = candle_width * 0.25;
            let ccx = content_left + thin_candle / 2.0;
            let tl = (content_left + thin_candle + spacing.candle_to_cluster).min(content_right);
            (ccx, tl)
        };

        Self {
            table_left,
            table_right: content_right,
            candle_center_x,
        }
    }
}

struct TableArea {
    table_left: f32,
    table_right: f32,
}

impl TableArea {
    fn new(
        frame: &mut canvas::Frame,
        price_to_y: &impl Fn(Price) -> f32,
        table_layout: &TableLayout,
        candle_width: f32,
        kline: &Kline,
        palette: &Palette,
    ) -> Self {
        draw_footprint_kline(
            frame,
            price_to_y,
            table_layout.candle_center_x,
            candle_width,
            kline,
            palette,
        );

        Self {
            table_left: table_layout.table_left,
            table_right: table_layout.table_right,
        }
    }

    fn width(&self) -> f32 {
        (self.table_right - self.table_left).max(0.0)
    }
}

pub(super) struct FootprintSummaryLayout {
    text_size: f32,
    gap: f32,
    line_gap: f32,
}

impl FootprintSummaryLayout {
    /// Computes the text size, gap, and line gap for footprint summary text.
    /// Scales the font down when the on-screen cell height is too small.
    fn new(cell_height: f32, scaling: f32) -> FootprintSummaryLayout {
        const MIN_SCREEN_CELL_H_PX: f32 = 6.0;
        const MIN_TEXT_SIZE_PX: f32 = 3.0;
        const SUMMARY_GAP_PX: f32 = 8.0;
        const SUMMARY_LINE_GAP_PX: f32 = 2.0;

        let max_text_size = style::text_size::TINY;
        let screen_cell_h = cell_height * scaling;
        let text_size = if screen_cell_h < MIN_SCREEN_CELL_H_PX {
            (max_text_size * (screen_cell_h / MIN_SCREEN_CELL_H_PX)).max(MIN_TEXT_SIZE_PX)
        } else {
            max_text_size
        };

        let gap = SUMMARY_GAP_PX / scaling;
        let line_gap = SUMMARY_LINE_GAP_PX / scaling;

        FootprintSummaryLayout {
            text_size,
            gap,
            line_gap,
        }
    }

    pub(super) fn padding(cell_height: f32, scaling: f32, tick_size: f32) -> f32 {
        if cell_height <= f32::EPSILON {
            return 0.0;
        }

        let layout = Self::new(cell_height, scaling);

        let first_line_bottom = layout.gap + layout.text_size;
        let second_line_bottom = first_line_bottom + layout.line_gap + layout.text_size;

        let summary_ticks = second_line_bottom / cell_height;
        summary_ticks * tick_size
    }
}

#[inline]
pub(super) fn price_padding_from_pixels(cell_height: f32, tick_size: f32) -> f32 {
    const OUTER_BOUND_PADDING_PX: f32 = 4.0;

    if cell_height <= f32::EPSILON {
        return 0.0;
    }

    (OUTER_BOUND_PADDING_PX / cell_height) * tick_size
}

#[cfg(test)]
mod tests {
    use super::{
        FOOTPRINT_CELL_MAX_ALPHA, FOOTPRINT_CELL_MIN_ALPHA, FootprintCellLayout, ImbalanceSide,
        MIN_CANDLE_BODY_HEIGHT, candle_body_span, candle_border_color, footprint_bar_alpha,
        footprint_cell_alpha, format_footprint_delta, format_signed_change, grid_step,
        resolve_cell_text_color,
    };
    use crate::chart::kline::render::ContentGaps;
    use data::chart::kline::ClusterKind;
    use data::config::theme::{composite_color, contrast_ratio, relative_luminance};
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
    fn footprint_cell_alpha_softens_mid_tones_and_bounds_fill() {
        let min = footprint_cell_alpha(0.0);
        let mid = footprint_cell_alpha(0.5);
        let high = footprint_cell_alpha(1.0);

        assert_eq!(min, FOOTPRINT_CELL_MIN_ALPHA);
        assert_eq!(high, FOOTPRINT_CELL_MAX_ALPHA);
        assert!(min < mid && mid < high);
        const { assert!(FOOTPRINT_CELL_MAX_ALPHA <= 0.55) };
        assert!(mid < high * 0.6);
        assert!(footprint_bar_alpha(true) < footprint_bar_alpha(false));
        assert!(footprint_bar_alpha(false) < 1.0);
    }

    #[test]
    fn footprint_cell_text_color_keeps_best_contrast() {
        let palette = Theme::Dark.palette();
        let default_color = palette.background.weakest.text;
        let fill = palette
            .success
            .base
            .color
            .scale_alpha(footprint_cell_alpha(1.0));
        let background = composite_color(fill, palette.background.base.color);
        let chosen = resolve_cell_text_color(fill, default_color, palette);

        assert_eq!(
            chosen,
            ImbalanceSide::Buy.volume_text_color(100.0, 100.0, default_color, palette)
        );
        assert!(contrast_ratio(chosen, background) >= contrast_ratio(default_color, background));
        assert_eq!(
            chosen,
            if contrast_ratio(background, palette.background.base.color)
                > contrast_ratio(background, default_color)
            {
                palette.background.base.color
            } else {
                default_color
            }
        );
    }

    #[test]
    fn signed_delta_and_change_strings_include_explicit_signs() {
        assert_eq!(format_footprint_delta(1500.0), "Δ: +1.50k");
        assert_eq!(format_footprint_delta(-1500.0), "Δ: -1.50k");
        assert_eq!(format_footprint_delta(0.0), "Δ: +0");
        assert_eq!(format_signed_change(1.5, 1.5, 2), "Δ +1.50 (+1.50%)");
        assert_eq!(format_signed_change(-0.25, -0.5, 2), "Δ -0.25 (-0.50%)");
    }

    #[test]
    fn table_footprint_text_starts_at_compact_cell_widths() {
        let palette = Theme::Dark.palette();
        let layout = FootprintCellLayout {
            cell_w: 80.0,
            cell_h: 24.0,
            candle_w: 8.0,
            pal: palette,
            cluster: ClusterKind::Table,
            gaps: ContentGaps::from_view(8.0, 1.0),
        };
        assert!(layout.should_show_text(1.0));
        assert!(layout.text_size(1.0) >= 7.0);

        let narrow = FootprintCellLayout {
            cell_w: 54.0,
            ..layout
        };
        assert!(narrow.should_show_text(1.0));
        let too_narrow = FootprintCellLayout {
            cell_w: 53.0,
            ..narrow
        };
        assert!(!too_narrow.should_show_text(1.0));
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
