use crate::{
    chart::gex::GexChart,
    modal::pane::{Modal, mini_tickers_list::MiniPanel},
    style,
    widget::{self, link_group_button, pick_list},
};
use exchange::TickerInfo;
use iced::{
    Alignment, Element, Length,
    widget::{button, container, pane_grid, responsive, row, text, tooltip},
};

use super::{Content, Event, Message, State};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GexLiquidityReferenceSource {
    Persisted,
    LinkGroup,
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
        bool,
        Option<TickerInfo>,
        Option<GexLiquidityReferenceSource>,
    )> {
        let Content::Gex {
            chart,
            underlying,
            liquidity_reference,
            liquidity_reference_source,
            ..
        } = &self.content
        else {
            return None;
        };
        Some((
            *underlying,
            chart
                .as_ref()
                .is_some_and(|chart| chart.config().liquidity_reference_follow_link_group),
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

    pub(super) fn view_gex_title(
        &self,
        id: pane_grid::Pane,
        panes: usize,
        maximized: bool,
        is_popout: bool,
        allow_native_popout: bool,
    ) -> Element<'_, Message> {
        container(responsive(move |size| -> Element<'_, Message> {
            let controls = if size.width >= 900.0 && self.modal != Some(Modal::Controls) {
                self.view_controls(id, panes, maximized, is_popout, allow_native_popout)
            } else {
                button(text("...").size(crate::style::text_size::EMPHASIS))
                    .on_press(Message::PaneEvent(id, Event::ShowModal(Modal::Controls)))
                    .style(move |theme, status| {
                        style::button::transparent(
                            theme,
                            status,
                            self.modal == Some(Modal::Controls)
                                || self.modal == Some(Modal::Settings),
                        )
                    })
                    .into()
            };
            row![self.view_gex_header(id, size.width), controls]
                .spacing(6)
                .padding([0, 4])
                .align_y(Alignment::Center)
                .height(28)
                .into()
        }))
        .height(28)
        .width(Length::Fill)
        .into()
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
        let (full_label, short_label) = if let Some(reference) = reference {
            let (symbol, _) = reference.ticker.display_symbol_and_type();
            (
                format!("Liquidity · {} · {symbol}", reference.exchange()),
                symbol.to_string(),
            )
        } else if required {
            (
                format!("Required · select {target} market"),
                format!("! {target}"),
            )
        } else {
            (
                "Choose liquidity market".to_string(),
                "+ Liquidity".to_string(),
            )
        };
        let label = if width >= 760.0 {
            full_label.clone()
        } else if width >= 370.0 {
            format!("Liquidity · {short_label}")
        } else if width >= 220.0 {
            short_label
        } else {
            "Liq".to_string()
        };
        let reference_button = button(
            container(
                text(label)
                    .size(crate::style::text_size::SMALL)
                    .wrapping(iced::widget::text::Wrapping::None),
            )
            .width(Length::Fill)
            .clip(true),
        )
        .width(Length::Fill)
        .height(widget::PANE_CONTROL_BTN_HEIGHT)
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
                !matches!(self.modal, Some(Modal::GexLiquidityReference(_))),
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
        let mut header = row![]
            .spacing(6)
            .align_y(Alignment::Center)
            .width(Length::Fill);
        if width >= 300.0 {
            header = header.push(link_group_button(id, self.link_group, |id| {
                Message::PaneEvent(id, Event::ShowModal(Modal::LinkGroup))
            }));
        }
        header = header.push(
            pick_list(
                GexChartAsset::ALL,
                Some(GexChartAsset::from_underlying(*underlying)),
                move |asset| Message::PaneEvent(id, Event::GexAssetSelected(asset)),
            )
            .text_size(crate::style::text_size::SECTION)
            .width(if width >= 300.0 { 82 } else { 64 }),
        );
        if width >= 600.0 {
            let source = match underlying {
                exchange::options::OptionsUnderlying::Gld => "GEX · QuantWheel GLD",
                exchange::options::OptionsUnderlying::Ndx => "GEX · QuantWheel NDX",
                _ => "GEX · Deribit",
            };
            header = header.push(text(source).size(crate::style::text_size::SMALL));
        }
        header.push(reference_button).into()
    }
}
