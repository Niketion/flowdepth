use crate::{
    chart::gex::GexChart,
    modal::pane::{Modal, mini_tickers_list::MiniPanel},
    style,
    widget::{self, pick_list},
};
use data::layout::pane::MarketSource;
use exchange::TickerInfo;
use iced::{
    Alignment, Element, Length,
    widget::{button, container, pane_grid, responsive, row, space, text, tooltip},
};

use super::view::{
    estimate_header_text_width, independent_badge, independent_badge_width, pane_header_hairline,
    pane_header_shell, should_expand_pane_actions,
};
use super::{Content, Event, Message, State};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GexLiquidityReferenceSource {
    Persisted,
    SingleCompatible,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GexChartAsset {
    Btc,
    Eth,
    Sol,
    Xau,
    Nq,
}

impl GexChartAsset {
    pub(super) const ALL: [Self; 5] = [Self::Btc, Self::Eth, Self::Sol, Self::Xau, Self::Nq];

    pub(super) const fn underlying(self) -> exchange::options::OptionsUnderlying {
        match self {
            Self::Btc => exchange::options::OptionsUnderlying::Btc,
            Self::Eth => exchange::options::OptionsUnderlying::Eth,
            Self::Sol => exchange::options::OptionsUnderlying::Sol,
            Self::Xau => exchange::options::OptionsUnderlying::Gld,
            Self::Nq => exchange::options::OptionsUnderlying::Ndx,
        }
    }

    const fn from_underlying(value: exchange::options::OptionsUnderlying) -> Self {
        match value {
            exchange::options::OptionsUnderlying::Btc => Self::Btc,
            exchange::options::OptionsUnderlying::Eth => Self::Eth,
            exchange::options::OptionsUnderlying::Sol => Self::Sol,
            exchange::options::OptionsUnderlying::Gld => Self::Xau,
            exchange::options::OptionsUnderlying::Ndx => Self::Nq,
        }
    }
}

impl std::fmt::Display for GexChartAsset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Btc => "BTC",
            Self::Eth => "ETH",
            Self::Sol => "SOL",
            Self::Xau => "XAU",
            Self::Nq => "NQ",
        })
    }
}

impl State {
    pub fn gex_liquidity_resolution(
        &self,
    ) -> Option<(
        exchange::options::OptionsUnderlying,
        Option<TickerInfo>,
        Option<GexLiquidityReferenceSource>,
    )> {
        let Content::Gex {
            chart,
            underlying,
            liquidity_reference,
            liquidity_reference_source,
            unsupported,
            ..
        } = &self.content
        else {
            return None;
        };
        if *unsupported {
            return None;
        }
        Some((
            *underlying,
            chart
                .as_ref()
                .and_then(GexChart::liquidity_reference)
                .or(*liquidity_reference),
            *liquidity_reference_source,
        ))
    }

    pub fn set_gex_liquidity_reference(
        &mut self,
        reference: Option<TickerInfo>,
        source: Option<GexLiquidityReferenceSource>,
    ) -> bool {
        let Content::Gex {
            chart,
            liquidity_reference,
            liquidity_reference_source,
            ..
        } = &mut self.content
        else {
            return false;
        };
        let changed = *liquidity_reference != reference || *liquidity_reference_source != source;
        *liquidity_reference = reference;
        *liquidity_reference_source = source;
        if let Some(chart) = chart {
            chart.set_liquidity_reference(reference);
        }
        if changed {
            self.gex_liquidity_missing_logged = false;
        }
        self.reconcile_gex_liquidity_stream();
        changed
    }

    pub fn log_gex_liquidity_missing_once(&mut self, reason: &str) {
        if self.gex_liquidity_missing_logged {
            return;
        }
        let Some((underlying, ..)) = self.gex_liquidity_resolution() else {
            return;
        };
        log::warn!(
            "GEX LiquidityReferenceMissing underlying={} reason={reason}",
            underlying
        );
        self.gex_liquidity_missing_logged = true;
    }

    pub(super) fn gex_header_left_width(&self, available_width: f32) -> f32 {
        let Content::Gex {
            underlying,
            chart,
            liquidity_reference,
            ..
        } = &self.content
        else {
            return 0.0;
        };
        let reference = chart
            .as_ref()
            .and_then(GexChart::liquidity_reference)
            .or(*liquidity_reference);
        let required = matches!(
            underlying,
            exchange::options::OptionsUnderlying::Gld | exchange::options::OptionsUnderlying::Ndx
        ) && reference.is_none();
        let target = if *underlying == exchange::options::OptionsUnderlying::Ndx {
            "NQ/NAS100"
        } else {
            "XAU/XAUT"
        };
        let reference_labels = reference.map(|reference| {
            let (symbol, _) = reference.ticker.display_symbol_and_type();
            (reference.exchange().to_string(), symbol.to_string())
        });
        let label = liquidity_header_label(
            available_width,
            reference_labels
                .as_ref()
                .map(|(exchange, symbol)| (exchange.as_str(), symbol.as_str())),
            required,
            target,
        );
        let title_width = estimate_header_text_width("GEX Options", style::text_size::PANE_TITLE);
        let asset_width = if available_width >= 300.0 { 82.0 } else { 64.0 };
        let reference_width =
            estimate_header_text_width(&label, style::text_size::TABLE_LABEL).min(260.0) + 14.0;

        let independent_width = if self.market_source() == MarketSource::Independent {
            independent_badge_width() + style::spacing::XS
        } else {
            0.0
        };

        title_width
            + asset_width
            + reference_width
            + independent_width
            + style::spacing::XS * 2.0
            + style::spacing::XS * 2.0
    }

    pub(super) fn view_gex_title(
        &self,
        id: pane_grid::Pane,
        panes: usize,
        maximized: bool,
        is_popout: bool,
        allow_native_popout: bool,
    ) -> Element<'_, Message> {
        let inner = container(responsive(move |size| -> Element<'_, Message> {
            let left_width = self.gex_header_left_width(size.width);
            let action_count = self.pane_action_count(panes, is_popout, allow_native_popout);
            let controls_modal_open = self.modal == Some(Modal::Controls);
            let expanded = should_expand_pane_actions(
                size.width,
                left_width,
                action_count,
                controls_modal_open,
            );
            let controls: Element<'_, Message> = if expanded {
                self.view_controls(id, panes, maximized, is_popout, allow_native_popout)
            } else {
                self.view_compact_pane_controls(id)
            };
            let header: Element<'_, Message> = row![
                container(
                    row![self.view_gex_header(id, size.width), space::horizontal()]
                        .align_y(Alignment::Center)
                )
                .width(Length::Fill)
                .clip(true),
                controls
            ]
            .spacing(style::spacing::XS)
            .padding([0.0, style::spacing::XS])
            .align_y(Alignment::Center)
            .height(style::sizing::PANE_HEADER_HEIGHT)
            .into();

            container(iced::widget::stack![header, pane_header_hairline()])
                .width(Length::Fill)
                .height(Length::Fixed(style::sizing::PANE_HEADER_HEIGHT))
                .into()
        }))
        .height(style::sizing::PANE_HEADER_HEIGHT)
        .width(Length::Fill)
        .into();

        pane_header_shell(inner)
    }

    fn view_gex_header(&self, id: pane_grid::Pane, width: f32) -> Element<'_, Message> {
        let Content::Gex {
            underlying,
            chart,
            liquidity_reference,
            ..
        } = &self.content
        else {
            return row![].into();
        };
        let reference = chart
            .as_ref()
            .and_then(GexChart::liquidity_reference)
            .or(*liquidity_reference);
        let required = matches!(
            underlying,
            exchange::options::OptionsUnderlying::Gld | exchange::options::OptionsUnderlying::Ndx
        ) && reference.is_none();
        let target = if *underlying == exchange::options::OptionsUnderlying::Ndx {
            "NQ/NAS100"
        } else {
            "XAU/XAUT"
        };
        let reference_labels = reference.map(|reference| {
            let (symbol, _) = reference.ticker.display_symbol_and_type();
            (reference.exchange().to_string(), symbol.to_string())
        });
        let label = liquidity_header_label(
            width,
            reference_labels
                .as_ref()
                .map(|(exchange, symbol)| (exchange.as_str(), symbol.as_str())),
            required,
            target,
        );
        let full_label = match &reference_labels {
            Some((exchange, symbol)) => format!("Liquidity · {exchange} · {symbol}"),
            None if required => format!("Required · select {target} market"),
            None => "Choose liquidity market".to_string(),
        };
        let reference_button = button(
            container(
                text(label)
                    .size(style::text_size::TABLE_LABEL)
                    .font(style::UI_FONT_MEDIUM)
                    .wrapping(iced::widget::text::Wrapping::None),
            )
            .width(Length::Shrink.max(260.0))
            .clip(true),
        )
        .width(Length::Shrink)
        .height(widget::PANE_CONTROL_BTN_HEIGHT)
        .padding([2.0, 6.0])
        .on_press(Message::PaneEvent(
            id,
            Event::ShowModal(Modal::GexLiquidityReference(
                MiniPanel::for_options_underlying(*underlying),
            )),
        ))
        .style(move |theme, status| {
            style::button::modifier(
                theme,
                status,
                matches!(self.modal, Some(Modal::GexLiquidityReference(_))),
            )
        });
        let explanation = if required {
            format!("{full_label}. Its live price is required to convert option strikes.")
        } else {
            full_label
        };
        let reference_button = iced::widget::tooltip(
            reference_button,
            container(text(explanation))
                .style(style::tooltip)
                .padding(8),
            tooltip::Position::Bottom,
        )
        .delay(widget::DEFAULT_TOOLTIP_DELAY);
        let mut header = row![
            text("GEX Options")
                .size(style::text_size::PANE_TITLE)
                .font(style::UI_FONT_SEMIBOLD)
                .style(style::title_text)
                .align_y(Alignment::Center)
                .line_height(1.4)
                .wrapping(iced::widget::text::Wrapping::None)
        ]
        .spacing(style::spacing::XS)
        .align_y(Alignment::Center);
        header = header.push(
            pick_list(
                GexChartAsset::ALL,
                Some(GexChartAsset::from_underlying(*underlying)),
                move |asset| Message::PaneEvent(id, Event::GexAssetSelected(asset)),
            )
            .text_size(style::text_size::TABLE_LABEL)
            .line_height(iced::Pixels(18.0))
            .padding([2.0, 6.0])
            .width(if width >= 300.0 { 82 } else { 64 }),
        );
        header = header.push(reference_button);
        if self.market_source() == MarketSource::Independent {
            header = header.push(independent_badge());
        }
        header.into()
    }
}

fn liquidity_header_label(
    width: f32,
    reference: Option<(&str, &str)>,
    required: bool,
    target: &str,
) -> String {
    match reference {
        Some((exchange, symbol)) => {
            if width >= 760.0 {
                format!("Liquidity · {exchange} · {symbol}")
            } else if width >= 370.0 {
                format!("Liquidity · {symbol}")
            } else if width >= 220.0 {
                symbol.to_string()
            } else {
                "Liq".to_string()
            }
        }
        None if required => {
            if width >= 760.0 {
                format!("Required · select {target} market")
            } else if width >= 370.0 {
                format!("Liquidity · ! {target}")
            } else if width >= 220.0 {
                format!("! {target}")
            } else {
                "Liq".to_string()
            }
        }
        None => {
            if width >= 760.0 {
                "Choose liquidity market".to_string()
            } else if width >= 220.0 {
                "+ Liquidity".to_string()
            } else {
                "Liq".to_string()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn liquidity_header_label_never_garbles_unset_state() {
        for width in [
            0.0, 80.0, 219.0, 220.0, 369.0, 370.0, 500.0, 759.0, 760.0, 1200.0,
        ] {
            let label = liquidity_header_label(width, None, false, "XAU/XAUT");
            assert_ne!(label, "Liquidity · + Liquidity");
            assert!(!label.contains("Liquidity · +"));
            if width < 760.0 {
                assert!(!label.starts_with("Liquidity"));
            }
        }
        assert_eq!(
            liquidity_header_label(760.0, None, false, "XAU/XAUT"),
            "Choose liquidity market"
        );
        assert_eq!(
            liquidity_header_label(759.0, None, false, "XAU/XAUT"),
            "+ Liquidity"
        );
        assert_eq!(
            liquidity_header_label(370.0, None, false, "XAU/XAUT"),
            "+ Liquidity"
        );
        assert_eq!(
            liquidity_header_label(220.0, None, false, "XAU/XAUT"),
            "+ Liquidity"
        );
        assert_eq!(
            liquidity_header_label(219.0, None, false, "XAU/XAUT"),
            "Liq"
        );
    }

    #[test]
    fn liquidity_header_label_keeps_reference_and_required_states() {
        assert_eq!(
            liquidity_header_label(800.0, Some(("Bybit Linear", "BTCUSDT")), false, "XAU/XAUT"),
            "Liquidity · Bybit Linear · BTCUSDT"
        );
        assert_eq!(
            liquidity_header_label(500.0, Some(("Bybit Linear", "BTCUSDT")), false, "XAU/XAUT"),
            "Liquidity · BTCUSDT"
        );
        assert_eq!(
            liquidity_header_label(300.0, Some(("Bybit Linear", "BTCUSDT")), false, "XAU/XAUT"),
            "BTCUSDT"
        );
        assert_eq!(
            liquidity_header_label(200.0, Some(("Bybit Linear", "BTCUSDT")), false, "XAU/XAUT"),
            "Liq"
        );
        assert_eq!(
            liquidity_header_label(800.0, None, true, "NQ/NAS100"),
            "Required · select NQ/NAS100 market"
        );
        assert_eq!(
            liquidity_header_label(500.0, None, true, "NQ/NAS100"),
            "Liquidity · ! NQ/NAS100"
        );
        assert_eq!(
            liquidity_header_label(300.0, None, true, "NQ/NAS100"),
            "! NQ/NAS100"
        );
        assert_eq!(
            liquidity_header_label(200.0, None, true, "NQ/NAS100"),
            "Liq"
        );
    }
}
