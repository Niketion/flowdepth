use crate::chart::comparison::ComparisonChart;
use crate::modal::pane::{Modal, mini_tickers_list::MiniPanel};
use crate::screen::dashboard::pane::{Event, Message};
use crate::screen::dashboard::panel::timeandsales;
use crate::split_column;
use crate::widget::{classic_slider_row, labeled_slider};
use crate::{style, tooltip, widget::scrollable_content};

use data::chart::heatmap::HeatmapStudy;
use data::chart::kline::FootprintStudy;
use data::chart::{
    KlineChartKind,
    heatmap::{self, CoalesceKind},
    kline::ClusterKind,
};
use data::layout::pane::{MarketSource, VisualConfig};
use data::panel::ladder;
use data::panel::timeandsales::{StackedBar, StackedBarRatio, TickerDisplay, TimeFormat};
use data::util::format_with_commas;
use exchange::TickerInfo;

use crate::widget::pick_list;
use iced::widget::{checkbox, space};
use iced::{
    Alignment, Element, Length,
    widget::{
        button, column, container, pane_grid, radio, row, slider, text,
        tooltip::Position as TooltipPosition,
    },
};
use std::time::Duration;

fn cfg_view_container<'a, T>(max_width: u32, content: T) -> Element<'a, Message>
where
    T: Into<Element<'a, Message>>,
{
    container(scrollable_content(content))
        .width(Length::Shrink.max(max_width))
        .padding(28)
        .style(style::chart_modal)
        .into()
}

fn market_source_section<'a>(
    pane: pane_grid::Pane,
    market_source: MarketSource,
    workspace_market: Option<TickerInfo>,
    gex: bool,
) -> Element<'a, Message> {
    let workspace_subtitle = workspace_market.map_or_else(
        || "Follow workspace market".to_string(),
        |market| {
            let (symbol, market_kind) = market.ticker.display_symbol_and_type();
            format!(
                "Follow {} {}",
                symbol,
                crate::screen::shell::format_market_tag(market_kind)
            )
        },
    );
    let change_market = button(
        text("Change market")
            .size(crate::style::text_size::SMALL)
            .wrapping(iced::widget::text::Wrapping::None),
    )
    .style(style::controls::standard_button)
    .padding([2.0, 6.0])
    .on_press(Message::PaneEvent(
        pane,
        Event::ShowModal(Modal::MiniTickersList(if gex {
            MiniPanel::for_supported_options()
        } else {
            MiniPanel::new()
        })),
    ));
    column![
        text("Market source").size(crate::style::text_size::SECTION),
        column![
            radio(
                "Workspace market",
                MarketSource::Workspace,
                Some(market_source),
                move |source| Message::PaneEvent(pane, Event::SetMarketSource(source)),
            ),
            text(workspace_subtitle)
                .size(crate::style::text_size::SMALL)
                .style(style::secondary_text),
        ]
        .spacing(2),
        column![
            row![
                radio(
                    "Independent market",
                    MarketSource::Independent,
                    Some(market_source),
                    move |source| Message::PaneEvent(pane, Event::SetMarketSource(source)),
                ),
                change_market,
            ]
            .spacing(style::spacing::XS)
            .align_y(Alignment::Center),
            text("Use this pane's own instrument")
                .size(crate::style::text_size::SMALL)
                .style(style::secondary_text),
        ]
        .spacing(2),
    ]
    .spacing(8)
    .into()
}

fn trade_bubble_controls<'a>(
    cfg: heatmap::Config,
    pane: pane_grid::Pane,
) -> (Element<'a, Message>, Element<'a, Message>) {
    let trade_bubbles = cfg.trade_bubbles;
    let change_bubbles = move |trade_bubbles| {
        Message::VisualConfigChanged(
            pane,
            VisualConfig::Heatmap(heatmap::Config {
                trade_bubbles,
                ..cfg
            }),
            false,
        )
    };
    let select_bubble_mode = move |mode| {
        change_bubbles(heatmap::TradeBubbleConfig {
            mode,
            ..trade_bubbles
        })
    };
    let mode_controls: Element<'a, Message> = row![
        radio(
            "Fixed",
            heatmap::TradeBubbleMode::Fixed,
            Some(trade_bubbles.mode),
            select_bubble_mode
        ),
        radio(
            "By volume",
            heatmap::TradeBubbleMode::ByVolume,
            Some(trade_bubbles.mode),
            select_bubble_mode
        ),
    ]
    .spacing(16)
    .into();
    let slider: Element<'a, Message> = match trade_bubbles.mode {
        heatmap::TradeBubbleMode::Fixed => classic_slider_row(
            text("Bubble size"),
            slider(
                heatmap::TradeBubbleConfig::DIAMETER,
                trade_bubbles.diameter_px,
                move |diameter_px| {
                    change_bubbles(heatmap::TradeBubbleConfig {
                        diameter_px,
                        ..trade_bubbles
                    })
                },
            )
            .step(1u8)
            .into(),
            Some(
                text(format!("{} px", trade_bubbles.diameter_px))
                    .size(crate::style::text_size::EMPHASIS),
            ),
        ),
        heatmap::TradeBubbleMode::ByVolume => classic_slider_row(
            text("Bubble scale"),
            slider(
                heatmap::TradeBubbleConfig::SCALE,
                trade_bubbles.scale_pct,
                move |scale_pct| {
                    change_bubbles(heatmap::TradeBubbleConfig {
                        scale_pct,
                        ..trade_bubbles
                    })
                },
            )
            .step(10u16)
            .into(),
            Some(
                text(format!("{}%", trade_bubbles.scale_pct))
                    .size(crate::style::text_size::EMPHASIS),
            ),
        ),
    };
    (mode_controls, slider)
}

pub fn heatmap_cfg_view<'a>(
    cfg: heatmap::Config,
    pane: pane_grid::Pane,
    study_config: &'a study::Configurator<HeatmapStudy>,
    studies: &'a [HeatmapStudy],
    basis: data::chart::Basis,
    market_source: MarketSource,
    workspace_market: Option<TickerInfo>,
) -> Element<'a, Message> {
    let trade_size_slider = {
        let filter = cfg.trade_size_filter;
        labeled_slider(
            "Trade",
            0.0..=50000.0,
            filter,
            move |value| {
                Message::VisualConfigChanged(
                    pane,
                    VisualConfig::Heatmap(heatmap::Config {
                        trade_size_filter: value,
                        ..cfg
                    }),
                    false,
                )
            },
            |value| format!(">${}", format_with_commas(*value as f64)),
            Some(500.0),
        )
    };

    let order_size_slider = {
        let filter = cfg.order_size_filter;
        labeled_slider(
            "Order",
            0.0..=500_000.0,
            filter,
            move |value| {
                Message::VisualConfigChanged(
                    pane,
                    VisualConfig::Heatmap(heatmap::Config {
                        order_size_filter: value,
                        ..cfg
                    }),
                    false,
                )
            },
            |value| format!(">${}", format_with_commas(*value as f64)),
            Some(5000.0),
        )
    };

    let (bubble_mode_controls, bubble_slider) = trade_bubble_controls(cfg, pane);

    let coalescer_cfg: Option<Element<_>> = if let Some(coalescing) = cfg.coalescing {
        let threshold_pct = coalescing.threshold();

        let coalescer_kinds = {
            let average = radio(
                "Average",
                CoalesceKind::Average(threshold_pct),
                Some(coalescing),
                move |value| {
                    Message::VisualConfigChanged(
                        pane,
                        VisualConfig::Heatmap(heatmap::Config {
                            coalescing: Some(value),
                            ..cfg
                        }),
                        false,
                    )
                },
            )
            .spacing(4);

            let first = radio(
                "First",
                CoalesceKind::First(threshold_pct),
                Some(coalescing),
                move |value| {
                    Message::VisualConfigChanged(
                        pane,
                        VisualConfig::Heatmap(heatmap::Config {
                            coalescing: Some(value),
                            ..cfg
                        }),
                        false,
                    )
                },
            )
            .spacing(4);

            let max = radio(
                "Max",
                CoalesceKind::Max(threshold_pct),
                Some(coalescing),
                move |value| {
                    Message::VisualConfigChanged(
                        pane,
                        VisualConfig::Heatmap(heatmap::Config {
                            coalescing: Some(value),
                            ..cfg
                        }),
                        false,
                    )
                },
            )
            .spacing(4);

            row![
                text("Merge method: "),
                row![average, first, max].spacing(12)
            ]
            .spacing(12)
        };

        let threshold_slider = classic_slider_row(
            text("Size similarity"),
            slider(0.05..=0.8, threshold_pct, move |value| {
                Message::VisualConfigChanged(
                    pane,
                    VisualConfig::Heatmap(heatmap::Config {
                        coalescing: Some(coalescing.with_threshold(value)),
                        ..cfg
                    }),
                    false,
                )
            })
            .step(0.05_f32)
            .into(),
            Some(
                text(format!("{:.0}%", threshold_pct * 100.0))
                    .size(crate::style::text_size::EMPHASIS),
            ),
        );

        Some(
            container(column![coalescer_kinds, threshold_slider].spacing(8))
                .style(style::controls::section_card)
                .padding(8)
                .into(),
        )
    } else {
        None
    };

    let size_filters_column = column![
        text("Size filters").size(crate::style::text_size::SECTION),
        column![trade_size_slider, order_size_slider].spacing(8),
    ]
    .spacing(8);

    let noise_filters_column = {
        let merge_checkbox = checkbox(cfg.coalescing.is_some())
            .style(style::controls::checkbox)
            .label("Merge orders if sizes are similar")
            .on_toggle(move |value| {
                Message::VisualConfigChanged(
                    pane,
                    VisualConfig::Heatmap(heatmap::Config {
                        coalescing: if value {
                            Some(CoalesceKind::Average(0.15))
                        } else {
                            None
                        },
                        ..cfg
                    }),
                    false,
                )
            });

        let mut col = column![
            text("Noise filters").size(crate::style::text_size::SECTION),
            merge_checkbox
        ]
        .spacing(8);
        if let Some(c) = coalescer_cfg {
            col = col.push(c);
        }
        col
    };

    let trade_viz_column = {
        let bubbles_3d_checkbox = checkbox(cfg.trade_bubbles_3d)
            .style(style::controls::checkbox)
            .label("3D trade bubbles")
            .on_toggle(move |trade_bubbles_3d| {
                Message::VisualConfigChanged(
                    pane,
                    VisualConfig::Heatmap(heatmap::Config {
                        trade_bubbles_3d,
                        ..cfg
                    }),
                    false,
                )
            });

        column![
            text("Trade visualization").size(crate::style::text_size::SECTION),
            bubble_mode_controls,
            bubble_slider,
            bubbles_3d_checkbox
        ]
        .spacing(8)
    };

    let study_cfg = study_config.view(studies, basis).map(move |msg| {
        Message::PaneEvent(
            pane,
            Event::StudyConfigurator(study::StudyMessage::Heatmap(msg)),
        )
    });

    let content = split_column![
        market_source_section(pane, market_source, workspace_market, false),
        size_filters_column,
        noise_filters_column,
        trade_viz_column,
        column![text("Studies").size(crate::style::text_size::SECTION), study_cfg].spacing(8),
        row![
            space::horizontal(),
            sync_all_button(pane, VisualConfig::Heatmap(cfg))
        ]
        ; spacing = 12, align_x = Alignment::Start
    ];

    cfg_view_container(360, content)
}

pub fn heatmap_shader_cfg_view<'a>(
    cfg: heatmap::Config,
    pane: pane_grid::Pane,
    study_config: &'a study::Configurator<HeatmapStudy>,
    studies: &'a [HeatmapStudy],
    basis: data::chart::Basis,
    market_source: MarketSource,
    workspace_market: Option<TickerInfo>,
) -> Element<'a, Message> {
    let trade_size_slider = {
        let filter = cfg.trade_size_filter;
        labeled_slider(
            "Trade",
            0.0..=50000.0,
            filter,
            move |value| {
                Message::VisualConfigChanged(
                    pane,
                    VisualConfig::Heatmap(heatmap::Config {
                        trade_size_filter: value,
                        ..cfg
                    }),
                    false,
                )
            },
            |value| format!(">${}", format_with_commas(*value as f64)),
            Some(500.0),
        )
    };

    let order_size_slider = {
        let filter = cfg.order_size_filter;
        labeled_slider(
            "Order",
            0.0..=500_000.0,
            filter,
            move |value| {
                Message::VisualConfigChanged(
                    pane,
                    VisualConfig::Heatmap(heatmap::Config {
                        order_size_filter: value,
                        ..cfg
                    }),
                    false,
                )
            },
            |value| format!(">${}", format_with_commas(*value as f64)),
            Some(5000.0),
        )
    };

    let (bubble_mode_controls, bubble_slider) = trade_bubble_controls(cfg, pane);

    let color_scheme_pick_list = pick_list(
        heatmap::HeatmapColorScheme::ALL,
        Some(cfg.color_scheme),
        move |color_scheme| {
            Message::VisualConfigChanged(
                pane,
                VisualConfig::Heatmap(heatmap::Config {
                    color_scheme,
                    ..cfg
                }),
                false,
            )
        },
    );

    let size_filters_column = column![
        text("Size filters").size(crate::style::text_size::SECTION),
        column![trade_size_slider, order_size_slider].spacing(8),
    ]
    .spacing(8);

    let appearance_column = column![
        text("Appearance").size(crate::style::text_size::SECTION),
        column![text("Color scheme"), color_scheme_pick_list].spacing(4),
    ]
    .spacing(8);

    let trade_viz_column = {
        let bubbles_3d_checkbox = checkbox(cfg.trade_bubbles_3d)
            .style(style::controls::checkbox)
            .label("3D trade bubbles")
            .on_toggle(move |trade_bubbles_3d| {
                Message::VisualConfigChanged(
                    pane,
                    VisualConfig::Heatmap(heatmap::Config {
                        trade_bubbles_3d,
                        ..cfg
                    }),
                    false,
                )
            });

        column![
            text("Trade visualization").size(crate::style::text_size::SECTION),
            bubble_mode_controls,
            bubble_slider,
            bubbles_3d_checkbox
        ]
        .spacing(8)
    };

    let study_cfg = study_config.view(studies, basis).map(move |msg| {
        Message::PaneEvent(
            pane,
            Event::StudyConfigurator(study::StudyMessage::Heatmap(msg)),
        )
    });

    let content = split_column![
        market_source_section(pane, market_source, workspace_market, false),
        size_filters_column,
        appearance_column,
        trade_viz_column,
        column![text("Studies").size(crate::style::text_size::SECTION), study_cfg].spacing(8),
        row![
            space::horizontal(),
            sync_all_button(pane, VisualConfig::Heatmap(cfg))
        ]
        ; spacing = 12, align_x = Alignment::Start
    ];

    cfg_view_container(360, content)
}

pub fn timesales_cfg_view<'a>(
    cfg: timeandsales::Config,
    pane: pane_grid::Pane,
    market_source: MarketSource,
    workspace_market: Option<TickerInfo>,
) -> Element<'a, Message> {
    let trade_size_column = {
        let filter = cfg.trade_size_filter;
        let slider = labeled_slider(
            "Trade",
            0.0..=50000.0,
            filter,
            move |value| {
                Message::VisualConfigChanged(
                    pane,
                    VisualConfig::TimeAndSales(timeandsales::Config {
                        trade_size_filter: value,
                        ..cfg
                    }),
                    false,
                )
            },
            |value| format!(">${}", format_with_commas(*value as f64)),
            Some(500.0),
        );

        column![
            text("Size filter").size(crate::style::text_size::SECTION),
            slider
        ]
        .spacing(8)
    };

    let retention_minutes = (cfg.trade_retention.as_secs_f32() / 60.0).max(1.0);
    let retention_slider = {
        let slider_ui = slider(1.0..=60.0, retention_minutes, move |new_minutes| {
            let mins = new_minutes.round().max(1.0) as u64;
            Message::VisualConfigChanged(
                pane,
                VisualConfig::TimeAndSales(timeandsales::Config {
                    trade_retention: Duration::from_secs(mins * 60),
                    ..cfg
                }),
                false,
            )
        })
        .step(1.0_f32);

        classic_slider_row(
            text("Keep trades for"),
            slider_ui.into(),
            Some(
                text(format!("≈ {} min", retention_minutes.round() as u64))
                    .size(crate::style::text_size::EMPHASIS),
            ),
        )
    };

    let history_column = column![
        row![
            text("History").size(crate::style::text_size::SECTION),
            tooltip(
                button("i").style(style::controls::standard_button),
                Some("Affects the stacked bar, colors and how much you can scroll down"),
                TooltipPosition::Top,
            )
        ]
        .spacing(4)
        .align_y(Alignment::Center),
        retention_slider
    ]
    .spacing(8);

    let stacked_bar: Element<_> = {
        let is_shown = cfg.stacked_bar.is_some();

        let enable_checkbox = checkbox(is_shown)
            .style(style::controls::checkbox)
            .label("Show stacked bar")
            .on_toggle({
                move |value| {
                    let current_ratio = cfg.stacked_bar.map(|h| h.ratio()).unwrap_or_default();
                    Message::VisualConfigChanged(
                        pane,
                        VisualConfig::TimeAndSales(timeandsales::Config {
                            stacked_bar: if value {
                                Some(StackedBar::Compact(current_ratio))
                            } else {
                                None
                            },
                            ..cfg
                        }),
                        false,
                    )
                }
            });

        let controls: Option<Element<_>> = cfg.stacked_bar.map(|hist| {
            let ratio = hist.ratio();
            let is_compact = matches!(hist, StackedBar::Compact(_));

            let compact = radio("Compact", true, Some(is_compact), {
                move |_v| {
                    Message::VisualConfigChanged(
                        pane,
                        VisualConfig::TimeAndSales(timeandsales::Config {
                            stacked_bar: Some(StackedBar::Compact(ratio)),
                            ..cfg
                        }),
                        false,
                    )
                }
            })
            .spacing(4);

            let full = radio("Full", false, Some(is_compact), {
                move |_v| {
                    Message::VisualConfigChanged(
                        pane,
                        VisualConfig::TimeAndSales(timeandsales::Config {
                            stacked_bar: Some(StackedBar::Full(ratio)),
                            ..cfg
                        }),
                        false,
                    )
                }
            })
            .spacing(4);

            let metric_picklist = pick_list(StackedBarRatio::ALL, Some(ratio), move |new_ratio| {
                let new_hist = Some(match cfg.stacked_bar {
                    Some(StackedBar::Full(_)) => StackedBar::Full(new_ratio),
                    _ => StackedBar::Compact(new_ratio),
                });
                Message::VisualConfigChanged(
                    pane,
                    VisualConfig::TimeAndSales(timeandsales::Config {
                        stacked_bar: new_hist,
                        ..cfg
                    }),
                    false,
                )
            });

            column![
                iced::widget::rule::horizontal(1),
                text("Mode").size(crate::style::text_size::BODY),
                row![compact, full].spacing(12),
                text("Metric").size(crate::style::text_size::BODY),
                metric_picklist,
            ]
            .spacing(8)
            .into()
        });

        let mut inner = column![enable_checkbox]
            .width(Length::Fill)
            .padding(4)
            .spacing(8);

        if let Some(ctrls) = controls {
            inner = inner.push(ctrls);
        }

        container(inner)
            .style(style::controls::section_card)
            .padding(8)
            .into()
    };

    let change_display = move |ticker_display| {
        Message::VisualConfigChanged(
            pane,
            VisualConfig::TimeAndSales(timeandsales::Config {
                ticker_display,
                ..cfg
            }),
            false,
        )
    };
    let content = split_column![
        market_source_section(pane, market_source, workspace_market, false),
        trade_size_column,
        column![
            text("Ticker display").size(crate::style::text_size::SECTION),
            row![
                radio("Icon", TickerDisplay::Icon, Some(cfg.ticker_display), change_display),
                radio("Icon + ticker", TickerDisplay::IconAndTicker, Some(cfg.ticker_display), change_display)
            ].spacing(12),
            text("Time format").size(crate::style::text_size::SECTION),
            pick_list(TimeFormat::ALL, Some(cfg.time_format), move |time_format| {
                Message::VisualConfigChanged(pane, VisualConfig::TimeAndSales(timeandsales::Config { time_format, ..cfg }), false)
            }),
        ].spacing(8),
        history_column,
        stacked_bar,
        row![space::horizontal(), sync_all_button(pane, VisualConfig::TimeAndSales(cfg))],
        ; spacing = 12, align_x = Alignment::Start
    ];

    cfg_view_container(320, content)
}

pub fn comparison_cfg_view<'a>(
    pane: pane_grid::Pane,
    chart: &'a ComparisonChart,
    market_source: MarketSource,
    workspace_market: Option<TickerInfo>,
) -> Element<'a, Message> {
    let series = &chart.series;
    let series_editor = &chart.series_editor;

    let content = column![
        market_source_section(pane, market_source, workspace_market, false),
        series_editor.view(series).map(move |msg| {
            Message::PaneEvent(
                pane,
                Event::ComparisonChartInteraction(crate::chart::comparison::Message::Editor(msg)),
            )
        })
    ]
    .spacing(12);

    cfg_view_container(320, content)
}

pub fn gex_cfg_view<'a>(
    cfg: data::chart::gex::Config,
    pane: pane_grid::Pane,
    market_source: MarketSource,
    workspace_market: Option<TickerInfo>,
) -> Element<'a, Message> {
    use data::chart::gex::{GexExpiryFilter, GexSignModel};

    let model = pick_list(GexSignModel::ALL, Some(cfg.sign_model), move |sign_model| {
        Message::VisualConfigChanged(
            pane,
            VisualConfig::Gex(data::chart::gex::Config { sign_model, ..cfg }),
            false,
        )
    });
    let expiry = pick_list(
        GexExpiryFilter::ALL,
        Some(cfg.expiry_filter),
        move |expiry_filter| {
            Message::VisualConfigChanged(
                pane,
                VisualConfig::Gex(data::chart::gex::Config {
                    expiry_filter,
                    ..cfg
                }),
                false,
            )
        },
    );
    let max_strikes = slider(5..=100, cfg.max_visible_strikes as u32, move |value| {
        Message::VisualConfigChanged(
            pane,
            VisualConfig::Gex(data::chart::gex::Config {
                max_visible_strikes: value as usize,
                ..cfg
            }),
            false,
        )
    });
    let price_range = slider(5.0..=50.0, cfg.price_range_percent, move |value| {
        Message::VisualConfigChanged(
            pane,
            VisualConfig::Gex(data::chart::gex::Config {
                price_range_percent: value,
                ..cfg
            }),
            false,
        )
    });
    let min_oi = slider(0.0..=1_000.0, cfg.min_open_interest, move |value| {
        Message::VisualConfigChanged(
            pane,
            VisualConfig::Gex(data::chart::gex::Config {
                min_open_interest: value,
                ..cfg
            }),
            false,
        )
    });
    let min_gex = slider(0.0..=10_000_000.0, cfg.min_absolute_gex, move |value| {
        Message::VisualConfigChanged(
            pane,
            VisualConfig::Gex(data::chart::gex::Config {
                min_absolute_gex: value,
                ..cfg
            }),
            false,
        )
    });
    let liquidity_depth = slider(5.0..=100.0, cfg.liquidity_depth_bps, move |value| {
        Message::VisualConfigChanged(
            pane,
            VisualConfig::Gex(data::chart::gex::Config {
                liquidity_depth_bps: value,
                ..cfg
            }),
            false,
        )
    });
    let toggle =
        |label: &'static str, current: bool, update: fn(&mut data::chart::gex::Config, bool)| {
            checkbox(current)
                .style(style::controls::checkbox)
                .label(label)
                .on_toggle(move |value| {
                    let mut next = cfg;
                    update(&mut next, value);
                    Message::VisualConfigChanged(pane, VisualConfig::Gex(next), false)
                })
        };
    let content = column![
        market_source_section(pane, market_source, workspace_market, true),
        text("GEX model").size(crate::style::text_size::SECTION),
        model,
        text("Expiry filter").size(crate::style::text_size::SECTION),
        expiry,
        text(format!("Visible strikes: {}", cfg.max_visible_strikes)),
        max_strikes,
        text(format!("Price range: ±{:.0}%", cfg.price_range_percent)),
        price_range,
        text(format!(
            "Minimum OI: {:.1} {}",
            cfg.min_open_interest, "BTC/ETH/SOL"
        )),
        min_oi,
        text(format!(
            "Minimum absolute GEX: {}",
            crate::widget::chart::gex::format_exposure(cfg.min_absolute_gex)
        )),
        min_gex,
        text("Analytics panels").size(crate::style::text_size::SECTION),
        toggle(
            "Intrinsic pressure",
            cfg.show_intrinsic_stress_panel,
            |c, v| c.show_intrinsic_stress_panel = v
        ),
        toggle("Gamma vs Vega", cfg.show_gamma_vega_panel, |c, v| {
            c.show_gamma_vega_panel = v
        }),
        toggle(
            "Liquidity impact",
            cfg.show_gamma_liquidity_panel,
            |c, v| c.show_gamma_liquidity_panel = v
        ),
        text(format!(
            "Liquidity depth range: ±{:.0} bps",
            cfg.liquidity_depth_bps
        )),
        liquidity_depth,
        toggle("Show call GEX", cfg.show_call_gex, |c, v| c.show_call_gex =
            v),
        toggle("Show put GEX", cfg.show_put_gex, |c, v| c.show_put_gex = v),
        toggle("Show net GEX", cfg.show_net_gex, |c, v| c.show_net_gex = v),
        toggle("Show absolute gamma", cfg.show_absolute_gamma, |c, v| c
            .show_absolute_gamma =
            v),
        toggle("Show source spot", cfg.show_current_price, |c, v| c
            .show_current_price =
            v),
        toggle("Show Call Wall", cfg.show_call_wall, |c, v| c
            .show_call_wall =
            v),
        toggle("Show Put Wall", cfg.show_put_wall, |c, v| c.show_put_wall =
            v),
        toggle("Show Gamma Flip", cfg.show_gamma_flip, |c, v| c
            .show_gamma_flip =
            v),
        toggle("Show summary", cfg.show_summary, |c, v| c.show_summary = v),
        text("Header fields").size(crate::style::text_size::SECTION),
        toggle("Net GEX", cfg.show_header_net_gex, |c, v| c
            .show_header_net_gex =
            v),
        toggle("Absolute GEX", cfg.show_header_absolute_gex, |c, v| c
            .show_header_absolute_gex =
            v),
        toggle("Gamma Flip", cfg.show_header_gamma_flip, |c, v| c
            .show_header_gamma_flip =
            v),
        toggle("Call Wall", cfg.show_header_call_wall, |c, v| c
            .show_header_call_wall =
            v),
        toggle("Put Wall", cfg.show_header_put_wall, |c, v| c
            .show_header_put_wall =
            v),
        toggle("Expiry", cfg.show_header_expiry, |c, v| c
            .show_header_expiry =
            v),
        toggle("Freshness", cfg.show_header_freshness, |c, v| c
            .show_header_freshness =
            v),
        toggle("Snapshot", cfg.show_header_snapshot, |c, v| c
            .show_header_snapshot =
            v),
        toggle("Model", cfg.show_header_model, |c, v| c.show_header_model =
            v),
        toggle("Derive flow (30m)", cfg.show_header_derive_flow, |c, v| c
            .show_header_derive_flow =
            v),
        row![
            space::horizontal(),
            sync_all_button(pane, VisualConfig::Gex(cfg))
        ]
    ]
    .spacing(8);
    cfg_view_container(360, content)
}

pub fn kline_cfg_view<'a>(
    study_config: &'a study::Configurator<FootprintStudy>,
    cfg: data::chart::kline::Config,
    kind: &'a KlineChartKind,
    pane: pane_grid::Pane,
    basis: data::chart::Basis,
    market_source: MarketSource,
    workspace_market: Option<TickerInfo>,
) -> Element<'a, Message> {
    let display_readout_section = {
        let data_labels_checkbox = tooltip(
            checkbox(cfg.data_labels_always_visible)
                .style(style::controls::checkbox)
                .label("Keep latest label visible")
                .on_toggle(move |value| {
                    Message::VisualConfigChanged(
                        pane,
                        VisualConfig::Kline(Box::new(data::chart::kline::Config {
                            data_labels_always_visible: value,
                            ..cfg
                        })),
                        false,
                    )
                }),
            Some("Show the latest datapoint label even when not hovering"),
            TooltipPosition::Top,
        );
        column![
            text("Data labels").size(crate::style::text_size::SECTION),
            data_labels_checkbox,
        ]
        .spacing(8)
    };

    let content = match kind {
        KlineChartKind::Candles => {
            split_column![
                market_source_section(pane, market_source, workspace_market, false),
                display_readout_section,
                row![
                    space::horizontal(),
                    sync_all_button(pane, VisualConfig::Kline(Box::new(cfg)))
                ],
                ; spacing = 12, align_x = Alignment::Start
            ]
        }
        KlineChartKind::Footprint {
            clusters,
            scaling,
            studies,
        } => {
            let cluster_picklist =
                pick_list(ClusterKind::ALL, Some(clusters), move |new_cluster_kind| {
                    Message::PaneEvent(pane, Event::ClusterKindSelected(new_cluster_kind))
                });

            let footprint_summary_checkbox = tooltip(
                checkbox(cfg.show_footprint_summary)
                    .style(style::controls::checkbox)
                    .label("Show footprint summary")
                    .on_toggle(move |value| {
                        Message::VisualConfigChanged(
                            pane,
                            VisualConfig::Kline(Box::new(data::chart::kline::Config {
                                show_footprint_summary: value,
                                ..cfg
                            })),
                            false,
                        )
                    }),
                Some("Show per-bar volume and delta below footprint candles"),
                TooltipPosition::Top,
            );

            let footprint_auto_grouping_checkbox = tooltip(
                checkbox(cfg.footprint_auto_grouping)
                    .style(style::controls::checkbox)
                    .label("Auto-group rows by zoom")
                    .on_toggle(move |value| {
                        Message::VisualConfigChanged(
                            pane,
                            VisualConfig::Kline(Box::new(data::chart::kline::Config {
                                footprint_auto_grouping: value,
                                ..cfg
                            })),
                            false,
                        )
                    }),
                Some(
                    "Group rows to stay readable at any zoom. Turn off to keep the exact static tick multiplier.",
                ),
                TooltipPosition::Top,
            );

            let scaling = {
                let picklist = pick_list(
                    data::chart::kline::ClusterScaling::ALL,
                    Some(scaling),
                    move |new_scaling| {
                        Message::PaneEvent(pane, Event::ClusterScalingSelected(new_scaling))
                    },
                );

                if let data::chart::kline::ClusterScaling::Hybrid { weight } = scaling {
                    let hybrid_slider = slider(0.0..=1.0, *weight, move |new_weight| {
                        Message::PaneEvent(
                            pane,
                            Event::ClusterScalingSelected(
                                data::chart::kline::ClusterScaling::Hybrid { weight: new_weight },
                            ),
                        )
                    })
                    .step(0.05_f32);

                    column![
                        picklist,
                        hybrid_slider,
                        text("Blend visible-range and per-candle scaling"),
                    ]
                    .spacing(8)
                } else {
                    column![picklist].spacing(8)
                }
            };

            let available_studies: Vec<_> = data::chart::kline::FootprintStudy::ALL.to_vec();

            let active_studies: Vec<_> = studies
                .iter()
                .copied()
                .filter(|study| {
                    available_studies
                        .iter()
                        .any(|available| available.is_same_type(study))
                })
                .collect();

            let study_cfg = study_config
                .view_available(&active_studies, basis, available_studies)
                .map(move |msg| {
                    Message::PaneEvent(
                        pane,
                        Event::StudyConfigurator(study::StudyMessage::Footprint(msg)),
                    )
                });

            let mut content = split_column![
                market_source_section(pane, market_source, workspace_market, false),
                display_readout_section,
                column![text("Footprint summary").size(crate::style::text_size::SECTION), footprint_summary_checkbox].spacing(8),
                column![text("Footprint rows").size(crate::style::text_size::SECTION), footprint_auto_grouping_checkbox].spacing(8),
                column![text("Cluster type").size(crate::style::text_size::SECTION), cluster_picklist].spacing(8),
                ; spacing = 12, align_x = Alignment::Start
            ];

            content = content.push(
                column![
                    text("Cluster scaling").size(crate::style::text_size::SECTION),
                    scaling
                ]
                .spacing(8),
            );

            content = content
                .push(
                    column![
                        text("Studies").size(crate::style::text_size::SECTION),
                        study_cfg
                    ]
                    .spacing(8),
                )
                .push(row![
                    space::horizontal(),
                    sync_all_button(pane, VisualConfig::Kline(Box::new(cfg)))
                ]);

            content
        }
    };

    cfg_view_container(360, content)
}

pub fn ladder_cfg_view<'a>(
    cfg: ladder::Config,
    pane: pane_grid::Pane,
    market_source: MarketSource,
    workspace_market: Option<TickerInfo>,
) -> Element<'a, Message> {
    let display_options = {
        let spread = checkbox(cfg.show_spread)
            .style(style::controls::checkbox)
            .label("Show Spread")
            .on_toggle(move |value| {
                Message::VisualConfigChanged(
                    pane,
                    VisualConfig::Ladder(ladder::Config {
                        show_spread: value,
                        ..cfg
                    }),
                    false,
                )
            });

        let chase_tracker = checkbox(cfg.show_chase_tracker)
            .style(style::controls::checkbox)
            .label("Show Chase Tracker")
            .on_toggle(move |value| {
                Message::VisualConfigChanged(
                    pane,
                    VisualConfig::Ladder(ladder::Config {
                        show_chase_tracker: value,
                        ..cfg
                    }),
                    false,
                )
            });

        column![
            text("Display Options").size(crate::style::text_size::SECTION),
            column![
                spread,
                row![
                    chase_tracker,
                    tooltip(
                        button("i").style(style::controls::standard_button),
                        Some("Highlights consecutive best-price moves and fades when momentum stalls.\nCalculated using raw ungrouped data."),
                        TooltipPosition::Top,
                    )
                ]
                .align_y(Alignment::Center)
                .spacing(4)
            ]
            .spacing(4)
        ]
        .spacing(8)
    };

    let retention_slider = {
        let retention_minutes = (cfg.trade_retention.as_secs_f32() / 60.0).max(1.0);

        let slider_ui = slider(1.0..=60.0, retention_minutes, move |new_minutes| {
            let mins = new_minutes.round().max(1.0) as u64;
            Message::VisualConfigChanged(
                pane,
                VisualConfig::Ladder(ladder::Config {
                    trade_retention: Duration::from_secs(mins * 60),
                    ..cfg
                }),
                false,
            )
        })
        .step(1.0_f32);

        classic_slider_row(
            text("Keep trades for"),
            slider_ui.into(),
            Some(
                text(format!("≈ {} min", retention_minutes.round() as u64))
                    .size(crate::style::text_size::EMPHASIS),
            ),
        )
    };

    let history_column = column![
        text("History").size(crate::style::text_size::SECTION),
        retention_slider
    ]
    .spacing(8);

    let content = split_column![
        market_source_section(pane, market_source, workspace_market, false),
        display_options,
        history_column,
        row![
            space::horizontal(),
            sync_all_button(pane, VisualConfig::Ladder(cfg))
        ],
        ; spacing = 12, align_x = Alignment::Start
    ];

    cfg_view_container(320, content)
}

fn sync_all_button<'a>(pane: pane_grid::Pane, config: VisualConfig) -> Element<'a, Message> {
    tooltip(
        button("Sync all")
            .style(style::controls::standard_button)
            .on_press(Message::VisualConfigChanged(pane, config, true)),
        Some("Apply configuration to similar panes"),
        TooltipPosition::Top,
    )
}

pub mod study {
    use crate::{
        split_column,
        style::{self, Icon, icon_text},
    };
    use data::chart::heatmap::{CLEANUP_THRESHOLD, HeatmapStudy, ProfileKind};
    use data::chart::kline::FootprintStudy;
    use iced::{
        Element, padding,
        widget::{button, checkbox, column, container, row, slider, space, text},
    };

    #[derive(Debug, Clone, Copy)]
    pub enum StudyMessage {
        Footprint(Message<FootprintStudy>),
        Heatmap(Message<HeatmapStudy>),
    }

    pub trait Study: Sized + Copy + 'static {
        fn is_same_type(&self, other: &Self) -> bool;
        fn all() -> Vec<Self>;
        fn view_config<'a>(
            &self,
            basis: data::chart::Basis,
            on_change: impl Fn(Self) -> Message<Self> + Copy + 'a,
        ) -> Element<'a, Message<Self>>;
    }

    impl Study for FootprintStudy {
        fn is_same_type(&self, other: &Self) -> bool {
            std::mem::discriminant(self) == std::mem::discriminant(other)
        }

        fn all() -> Vec<Self> {
            FootprintStudy::ALL.to_vec()
        }

        fn view_config<'a>(
            &self,
            _basis: data::chart::Basis,
            on_change: impl Fn(Self) -> Message<Self> + Copy + 'a,
        ) -> Element<'a, Message<Self>> {
            match *self {
                FootprintStudy::NPoC { lookback } => {
                    let slider_ui = slider(10.0..=400.0, lookback as f32, move |new_value| {
                        on_change(FootprintStudy::NPoC {
                            lookback: new_value as usize,
                        })
                    })
                    .step(10.0_f32);

                    column![text(format!("Lookback: {lookback} datapoints")), slider_ui]
                        .padding(8)
                        .spacing(4)
                        .into()
                }
                FootprintStudy::Imbalance {
                    threshold,
                    color_scale,
                    ignore_zeros,
                } => {
                    let qty_threshold = {
                        let info_text = text(format!("Ask:Bid threshold: {threshold}%"));

                        let threshold_slider =
                            slider(100.0..=800.0, threshold as f32, move |new_value| {
                                on_change(FootprintStudy::Imbalance {
                                    threshold: new_value as usize,
                                    color_scale,
                                    ignore_zeros,
                                })
                            })
                            .step(25.0_f32);

                        column![info_text, threshold_slider,].padding(8).spacing(4)
                    };

                    let color_scaling = {
                        let color_scale_enabled = color_scale.is_some();
                        let color_scale_value = color_scale.unwrap_or(100);

                        let color_scale_checkbox = checkbox(color_scale_enabled)
                            .style(style::controls::checkbox)
                            .label("Dynamic color scaling")
                            .on_toggle(move |is_enabled| {
                                on_change(FootprintStudy::Imbalance {
                                    threshold,
                                    color_scale: if is_enabled {
                                        Some(color_scale_value)
                                    } else {
                                        None
                                    },
                                    ignore_zeros,
                                })
                            });

                        if color_scale_enabled {
                            let scaling_slider = column![
                                text(format!("Opaque color at: {color_scale_value}x")),
                                slider(50.0..=2000.0, color_scale_value as f32, move |new_value| {
                                    on_change(FootprintStudy::Imbalance {
                                        threshold,
                                        color_scale: Some(new_value as usize),
                                        ignore_zeros,
                                    })
                                })
                                .step(50.0_f32)
                            ]
                            .spacing(2);

                            column![color_scale_checkbox, scaling_slider]
                                .padding(8)
                                .spacing(8)
                        } else {
                            column![color_scale_checkbox].padding(8)
                        }
                    };

                    let ignore_zeros_checkbox = {
                        let cbox = checkbox(ignore_zeros)
                            .style(style::controls::checkbox)
                            .label("Ignore zeros")
                            .on_toggle(move |is_checked| {
                                on_change(FootprintStudy::Imbalance {
                                    threshold,
                                    color_scale,
                                    ignore_zeros: is_checked,
                                })
                            });

                        column![cbox].padding(8).spacing(4)
                    };

                    split_column![qty_threshold, color_scaling, ignore_zeros_checkbox]
                        .padding(4)
                        .into()
                }
            }
        }
    }

    impl Study for HeatmapStudy {
        fn is_same_type(&self, other: &Self) -> bool {
            std::mem::discriminant(self) == std::mem::discriminant(other)
        }

        fn all() -> Vec<Self> {
            HeatmapStudy::ALL.to_vec()
        }

        fn view_config<'a>(
            &self,
            basis: data::chart::Basis,
            on_change: impl Fn(Self) -> Message<Self> + Copy + 'a,
        ) -> Element<'a, Message<Self>> {
            let interval_ms = match basis {
                data::chart::Basis::Time(interval) => interval.to_milliseconds(),
                data::chart::Basis::Tick(_) => {
                    return iced::widget::center(text(
                        "Heatmap studies are not supported for tick-based charts",
                    ))
                    .into();
                }
            };

            match self {
                HeatmapStudy::VolumeProfile(kind) => match kind {
                    ProfileKind::FixedWindow(datapoint_count) => {
                        let duration_secs = (*datapoint_count as u64 * interval_ms) / 1000;
                        let min_range = CLEANUP_THRESHOLD / 20;

                        let duration_text = if duration_secs < 60 {
                            format!("{} seconds", duration_secs)
                        } else {
                            let minutes = duration_secs / 60;
                            let seconds = duration_secs % 60;
                            if seconds == 0 {
                                format!("{} minutes", minutes)
                            } else {
                                format!("{}m {}s", minutes, seconds)
                            }
                        };

                        let slider = slider(
                            min_range as f32..=CLEANUP_THRESHOLD as f32,
                            *datapoint_count as f32,
                            move |new_datapoint_count| {
                                on_change(HeatmapStudy::VolumeProfile(ProfileKind::FixedWindow(
                                    new_datapoint_count as usize,
                                )))
                            },
                        )
                        .step(40.0_f32);

                        let switch_kind = button(text("Switch to visible range"))
                            .style(style::controls::standard_button)
                            .on_press(on_change(HeatmapStudy::VolumeProfile(
                                ProfileKind::VisibleRange,
                            )));

                        column![
                            row![space::horizontal(), switch_kind,],
                            text(format!(
                                "Window: {} datapoints ({})",
                                datapoint_count, duration_text
                            )),
                            slider,
                        ]
                        .padding(8)
                        .spacing(4)
                        .into()
                    }
                    ProfileKind::VisibleRange => {
                        let switch_kind = button(text("Switch to fixed window"))
                            .style(style::controls::standard_button)
                            .on_press(on_change(HeatmapStudy::VolumeProfile(
                                ProfileKind::FixedWindow(CLEANUP_THRESHOLD / 5_usize),
                            )));

                        column![row![space::horizontal(), switch_kind,],]
                            .padding(8)
                            .spacing(4)
                            .into()
                    }
                },
            }
        }
    }

    #[derive(Debug, Clone, Copy)]
    pub enum Message<S: Study> {
        CardToggled(S),
        StudyToggled(S, bool),
        StudyValueChanged(S),
    }

    pub enum Action<S: Study> {
        ToggleStudy(S, bool),
        ConfigureStudy(S),
    }

    pub struct Configurator<S: Study> {
        expanded_card: Option<S>,
    }

    impl<S: Study> Default for Configurator<S> {
        fn default() -> Self {
            Self {
                expanded_card: None,
            }
        }
    }

    impl<S: Study + ToString> Configurator<S> {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn update(&mut self, message: Message<S>) -> Option<Action<S>> {
            match message {
                Message::CardToggled(study) => {
                    let should_collapse = self
                        .expanded_card
                        .as_ref()
                        .is_some_and(|expanded| expanded.is_same_type(&study));

                    if should_collapse {
                        self.expanded_card = None;
                    } else {
                        self.expanded_card = Some(study);
                    }
                }
                Message::StudyToggled(study, is_checked) => {
                    return Some(Action::ToggleStudy(study, is_checked));
                }
                Message::StudyValueChanged(study) => {
                    return Some(Action::ConfigureStudy(study));
                }
            }

            None
        }

        pub fn view<'a>(
            &self,
            active_studies: &[S],
            basis: data::chart::Basis,
        ) -> Element<'a, Message<S>> {
            self.view_available(active_studies, basis, S::all())
        }

        pub fn view_available<'a>(
            &self,
            active_studies: &[S],
            basis: data::chart::Basis,
            available_studies: Vec<S>,
        ) -> Element<'a, Message<S>> {
            let mut content = column![].spacing(4);

            for available_study in available_studies {
                content =
                    content.push(self.create_study_row(available_study, active_studies, basis));
            }

            content.into()
        }

        fn create_study_row<'a>(
            &self,
            study: S,
            active_studies: &[S],
            basis: data::chart::Basis,
        ) -> Element<'a, Message<S>> {
            let (is_selected, study_config) = {
                let mut is_selected = false;
                let mut study_config = None;

                for s in active_studies {
                    if s.is_same_type(&study) {
                        is_selected = true;
                        study_config = Some(*s);
                        break;
                    }
                }
                (is_selected, study_config)
            };

            let checkbox = checkbox(is_selected)
                .style(style::controls::checkbox)
                .label(study_config.map_or(study.to_string(), |s| s.to_string()))
                .on_toggle(move |checked| Message::StudyToggled(study, checked));

            let mut checkbox_row = row![checkbox, space::horizontal()]
                .height(36)
                .align_y(iced::Alignment::Center)
                .padding(padding::left(8).right(4))
                .spacing(4);

            let is_expanded = self
                .expanded_card
                .as_ref()
                .is_some_and(|expanded| expanded.is_same_type(&study));

            if is_selected {
                checkbox_row = checkbox_row.push(
                    button(icon_text(Icon::Cog, 12))
                        .on_press(Message::CardToggled(study))
                        .style(move |theme, status| {
                            style::controls::icon_button(theme, status, is_expanded)
                        }),
                );
            }

            let mut column = column![checkbox_row];

            if is_expanded && let Some(config) = study_config {
                column = column.push(config.view_config(basis, Message::StudyValueChanged));
            }

            container(column)
                .style(style::controls::section_card)
                .into()
        }
    }
}
