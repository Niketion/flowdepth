use crate::screen::dashboard::pane::Message;
use crate::style;
use crate::widget::classic_slider_row;
use data::chart::heatmap;
use data::layout::pane::VisualConfig;
use exchange::adapter::Exchange;
use iced::{
    Element,
    widget::{checkbox, column, pane_grid, slider, text},
};

pub fn view<'a>(
    pane: pane_grid::Pane,
    cfg: heatmap::Config,
    exchange: Option<Exchange>,
) -> Element<'a, Message> {
    let update = move |detector: data::orderflow::iceberg::IcebergDetectorConfig| {
        Message::VisualConfigChanged(
            pane,
            VisualConfig::Heatmap(heatmap::Config {
                iceberg_detector: detector,
                ..cfg
            }),
            false,
        )
    };
    let detector = cfg.iceberg_detector;

    let mut controls = column![
        text("Detects possible iceberg or replenishment activity on Binance Linear using raw trades and repeated L2 orderbook refills. These are possible signals, not confirmed exchange-native iceberg orders.")
            .size(style::text_size::SMALL)
            .style(style::muted_text),
    ]
    .spacing(8);
    if exchange != Some(Exchange::BinanceLinear) {
        controls = controls.push(
            text("Supported on Binance Linear perpetual markets; inactive on other exchanges.")
                .size(style::text_size::SMALL)
                .style(style::muted_text),
        );
    }

    controls = controls
        .push(classic_slider_row(
            text("Distance from touch"),
            slider(
                0..=10,
                detector.max_distance_from_touch_ticks,
                move |value| {
                    update(data::orderflow::iceberg::IcebergDetectorConfig {
                        max_distance_from_touch_ticks: value,
                        ..detector
                    })
                },
            )
            .into(),
            Some(text(format!(
                "{} ticks",
                detector.max_distance_from_touch_ticks
            ))),
        ))
        .push(classic_slider_row(
            text("Reorder window"),
            slider(50..=500, detector.reorder_window_ms, move |value| {
                update(data::orderflow::iceberg::IcebergDetectorConfig {
                    reorder_window_ms: value,
                    ..detector
                })
            })
            .step(10u32)
            .into(),
            Some(text(format!("{} ms", detector.reorder_window_ms))),
        ))
        .push(classic_slider_row(
            text("Idle timeout"),
            slider(
                1_000..=15_000,
                detector.episode_idle_timeout_ms,
                move |value| {
                    update(data::orderflow::iceberg::IcebergDetectorConfig {
                        episode_idle_timeout_ms: value,
                        ..detector
                    })
                },
            )
            .step(500u32)
            .into(),
            Some(text(format!("{} ms", detector.episode_idle_timeout_ms))),
        ))
        .push(classic_slider_row(
            text("Max episode"),
            slider(
                5_000..=60_000,
                detector.episode_max_duration_ms,
                move |value| {
                    update(data::orderflow::iceberg::IcebergDetectorConfig {
                        episode_max_duration_ms: value,
                        ..detector
                    })
                },
            )
            .step(1_000u32)
            .into(),
            Some(text(format!(
                "{} s",
                detector.episode_max_duration_ms / 1_000
            ))),
        ))
        .push(classic_slider_row(
            text("Minimum refill cycles"),
            slider(1..=10, detector.minimum_refill_count, move |value| {
                update(data::orderflow::iceberg::IcebergDetectorConfig {
                    minimum_refill_count: value,
                    ..detector
                })
            })
            .into(),
            Some(text(detector.minimum_refill_count)),
        ))
        .push(classic_slider_row(
            text("Executed / displayed"),
            slider(
                1.0..=10.0,
                detector.minimum_executed_to_displayed,
                move |value| {
                    update(data::orderflow::iceberg::IcebergDetectorConfig {
                        minimum_executed_to_displayed: value,
                        ..detector
                    })
                },
            )
            .step(0.1)
            .into(),
            Some(text(format!(
                "{:.1}×",
                detector.minimum_executed_to_displayed
            ))),
        ))
        .push(classic_slider_row(
            text("Minimum refill ratio"),
            slider(0.1..=1.5, detector.minimum_refill_ratio, move |value| {
                update(data::orderflow::iceberg::IcebergDetectorConfig {
                    minimum_refill_ratio: value,
                    ..detector
                })
            })
            .step(0.05)
            .into(),
            Some(text(format!(
                "{:.0}%",
                detector.minimum_refill_ratio * 100.0
            ))),
        ))
        .push(classic_slider_row(
            text("Maximum adverse move"),
            slider(0..=10, detector.maximum_adverse_ticks, move |value| {
                update(data::orderflow::iceberg::IcebergDetectorConfig {
                    maximum_adverse_ticks: value,
                    ..detector
                })
            })
            .into(),
            Some(text(format!("{} ticks", detector.maximum_adverse_ticks))),
        ))
        .push(classic_slider_row(
            text("Minimum score"),
            slider(50..=100, detector.minimum_score, move |value| {
                update(data::orderflow::iceberg::IcebergDetectorConfig {
                    minimum_score: value,
                    ..detector
                })
            })
            .into(),
            Some(text(format!("{} / 100", detector.minimum_score))),
        ))
        .push(classic_slider_row(
            text("Marker retention"),
            slider(30..=900, detector.retention_seconds, move |value| {
                update(data::orderflow::iceberg::IcebergDetectorConfig {
                    retention_seconds: value,
                    ..detector
                })
            })
            .step(30u32)
            .into(),
            Some(text(format!("{} s", detector.retention_seconds))),
        ))
        .push(
            checkbox(detector.show_weak_candidates)
                .style(style::controls::checkbox)
                .label("Show weak candidates")
                .on_toggle(move |show_weak_candidates| {
                    update(data::orderflow::iceberg::IcebergDetectorConfig {
                        show_weak_candidates,
                        ..detector
                    })
                }),
        );

    controls.into()
}
