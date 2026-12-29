use super::Message;
use crate::style;
use iced::{
    Element,
    widget::{button, container, row, svg, text, tooltip},
};
use std::sync::OnceLock;

#[derive(Clone, Copy)]
#[repr(usize)]
pub(super) enum Icon {
    Refresh,
    Pause,
    Play,
    Filter,
    Reset,
    News,
    Link,
    Back,
    New,
    Clock,
    Shield,
    Globe,
    Chart,
    Network,
    Warning,
    Coin,
    Up,
    Down,
    Flat,
    Search,
    Check,
    Layers,
    Building,
    Scales,
}

pub(super) fn icon(which: Icon, size: u16) -> iced::widget::Svg<'static> {
    static HANDLES: OnceLock<Vec<svg::Handle>> = OnceLock::new();
    let handles = HANDLES.get_or_init(|| {
        vec![
            svg::Handle::from_memory(
                include_bytes!("../../../assets/ui/news/refresh.svg").as_slice(),
            ),
            svg::Handle::from_memory(
                include_bytes!("../../../assets/ui/news/pause.svg").as_slice(),
            ),
            svg::Handle::from_memory(include_bytes!("../../../assets/ui/news/play.svg").as_slice()),
            svg::Handle::from_memory(
                include_bytes!("../../../assets/ui/news/filter.svg").as_slice(),
            ),
            svg::Handle::from_memory(
                include_bytes!("../../../assets/ui/news/reset.svg").as_slice(),
            ),
            svg::Handle::from_memory(include_bytes!("../../../assets/ui/news/news.svg").as_slice()),
            svg::Handle::from_memory(include_bytes!("../../../assets/ui/news/link.svg").as_slice()),
            svg::Handle::from_memory(include_bytes!("../../../assets/ui/news/back.svg").as_slice()),
            svg::Handle::from_memory(include_bytes!("../../../assets/ui/news/new.svg").as_slice()),
            svg::Handle::from_memory(
                include_bytes!("../../../assets/ui/news/clock.svg").as_slice(),
            ),
            svg::Handle::from_memory(
                include_bytes!("../../../assets/ui/news/shield.svg").as_slice(),
            ),
            svg::Handle::from_memory(
                include_bytes!("../../../assets/ui/news/globe.svg").as_slice(),
            ),
            svg::Handle::from_memory(
                include_bytes!("../../../assets/ui/news/chart.svg").as_slice(),
            ),
            svg::Handle::from_memory(
                include_bytes!("../../../assets/ui/news/network.svg").as_slice(),
            ),
            svg::Handle::from_memory(
                include_bytes!("../../../assets/ui/news/warning.svg").as_slice(),
            ),
            svg::Handle::from_memory(include_bytes!("../../../assets/ui/news/coin.svg").as_slice()),
            svg::Handle::from_memory(include_bytes!("../../../assets/ui/news/up.svg").as_slice()),
            svg::Handle::from_memory(include_bytes!("../../../assets/ui/news/down.svg").as_slice()),
            svg::Handle::from_memory(include_bytes!("../../../assets/ui/news/flat.svg").as_slice()),
            svg::Handle::from_memory(
                include_bytes!("../../../assets/ui/news/search.svg").as_slice(),
            ),
            svg::Handle::from_memory(
                include_bytes!("../../../assets/ui/news/check.svg").as_slice(),
            ),
            svg::Handle::from_memory(
                include_bytes!("../../../assets/ui/news/layers.svg").as_slice(),
            ),
            svg::Handle::from_memory(
                include_bytes!("../../../assets/ui/news/building.svg").as_slice(),
            ),
            svg::Handle::from_memory(
                include_bytes!("../../../assets/ui/news/scales.svg").as_slice(),
            ),
        ]
    });
    svg(handles[which as usize].clone())
        .width(f32::from(size))
        .height(f32::from(size))
        .style(|theme: &iced::Theme, _| svg::Style {
            color: Some(style::UiTokens::from_theme(theme).text_secondary),
        })
}

pub(super) fn asset(symbol: &str, size: u16) -> Element<'static, Message> {
    static HANDLES: OnceLock<Vec<svg::Handle>> = OnceLock::new();
    let index = match symbol {
        "BTC" => 0,
        "ETH" => 1,
        "SOL" => 2,
        "LINK" => 3,
        "ZEC" => 4,
        "XMR" => 5,
        "LTC" => 6,
        _ => return icon(Icon::Coin, size).into(),
    };
    let handles = HANDLES.get_or_init(|| {
        vec![
            svg::Handle::from_memory(include_bytes!("../../../assets/ui/news/btc.svg").as_slice()),
            svg::Handle::from_memory(include_bytes!("../../../assets/ui/news/eth.svg").as_slice()),
            svg::Handle::from_memory(include_bytes!("../../../assets/ui/news/sol.svg").as_slice()),
            svg::Handle::from_memory(
                include_bytes!("../../../assets/ui/news/chainlink.svg").as_slice(),
            ),
            svg::Handle::from_memory(include_bytes!("../../../assets/ui/news/zec.svg").as_slice()),
            svg::Handle::from_memory(include_bytes!("../../../assets/ui/news/xmr.svg").as_slice()),
            svg::Handle::from_memory(include_bytes!("../../../assets/ui/news/ltc.svg").as_slice()),
        ]
    });
    svg(handles[index].clone())
        .width(f32::from(size))
        .height(f32::from(size))
        .into()
}

pub(super) fn category(name: &str) -> Icon {
    match name {
        "Security" => Icon::Shield,
        "Systemic risk" => Icon::Warning,
        "Macro" => Icon::Globe,
        "Regulation" => Icon::Scales,
        "Institutional" => Icon::Building,
        "Supply / listing" => Icon::Layers,
        "Network" => Icon::Network,
        _ => Icon::Chart,
    }
}

fn action_style(theme: &iced::Theme, status: button::Status, active: bool) -> button::Style {
    use iced::widget::button::Status;
    let tokens = style::UiTokens::from_theme(theme);
    let disabled = matches!(status, Status::Disabled);
    let hovered = matches!(status, Status::Hovered | Status::Pressed);
    button::Style {
        text_color: if disabled {
            tokens.text_disabled
        } else if active {
            tokens.accent
        } else {
            tokens.text_primary
        },
        background: Some(iced::Background::Color(if active {
            tokens.selection_bg
        } else if hovered {
            tokens.accent_subtle
        } else {
            tokens.panel_bg
        })),
        border: iced::Border {
            width: 1.0,
            radius: style::radius::SM.into(),
            color: if active {
                tokens.accent
            } else if disabled {
                tokens.border_subtle
            } else if hovered {
                tokens.border_strong
            } else {
                tokens.border_default
            },
        },
        ..Default::default()
    }
}

fn named_style(theme: &iced::Theme, status: button::Status, active: bool) -> button::Style {
    use iced::widget::button::Status;
    let tokens = style::UiTokens::from_theme(theme);
    let disabled = matches!(status, Status::Disabled);
    let hovered = matches!(status, Status::Hovered | Status::Pressed);
    button::Style {
        text_color: if disabled {
            tokens.text_disabled
        } else if active {
            tokens.text_primary
        } else {
            tokens.text_secondary
        },
        background: Some(iced::Background::Color(if active {
            tokens.selection_bg
        } else if hovered {
            tokens.accent_subtle
        } else {
            tokens.elevated_bg
        })),
        border: iced::Border {
            width: 1.0,
            radius: style::radius::SM.into(),
            color: if active {
                tokens.accent
            } else if disabled {
                tokens.border_subtle
            } else if hovered {
                tokens.border_strong
            } else {
                tokens.border_default
            },
        },
        ..Default::default()
    }
}

pub(super) fn action(
    which: Icon,
    label: &'static str,
    message: Option<Message>,
    active: bool,
) -> Element<'static, Message> {
    let enabled = message.is_some();
    let picture = icon(which, 18).style(move |theme: &iced::Theme, _| svg::Style {
        color: Some({
            let tokens = style::UiTokens::from_theme(theme);
            if active {
                tokens.accent
            } else if enabled {
                tokens.text_primary
            } else {
                tokens.text_disabled
            }
        }),
    });
    tooltip(
        button(container(picture).center(32))
            .padding(0)
            .on_press_maybe(message)
            .style(move |theme, status| action_style(theme, status, active)),
        container(text(label).size(style::text_size::SMALL))
            .padding(style::spacing::SM)
            .style(style::tooltip),
        tooltip::Position::Bottom,
    )
    .delay(crate::widget::DEFAULT_TOOLTIP_DELAY)
    .into()
}

pub(super) fn named_toggle(
    which: Icon,
    label: String,
    message: Message,
    active: bool,
) -> Element<'static, Message> {
    button(
        row![icon(which, 16), text(label).size(style::text_size::SMALL)]
            .spacing(style::spacing::XS)
            .align_y(iced::Alignment::Center),
    )
    .padding([style::spacing::XS, style::spacing::SM])
    .on_press(message)
    .style(move |theme, status| named_style(theme, status, active))
    .into()
}

pub(super) fn named_action(
    which: Icon,
    label: String,
    message: Message,
) -> Element<'static, Message> {
    named_toggle(which, label, message, false)
}
