//! FlowDepth overlays rendered on top of the upstream kline chart canvas.

pub(super) mod bubbles;
pub(crate) mod gex;
pub(crate) mod session_profile;
pub(crate) mod vwap;

use exchange::unit::Price;
use iced::Rectangle;

/// Screen-space viewport shared by overlay drawing helpers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct OverlayViewport {
    pub region: Rectangle,
    pub scaling: f32,
}

impl OverlayViewport {
    pub(crate) fn new(region: Rectangle, scaling: f32) -> Self {
        Self { region, scaling }
    }

    /// Convert a screen-pixel width into world units for the current zoom.
    pub(crate) fn screen_width_to_world(&self, screen_width: f32) -> f32 {
        screen_width / self.scaling.max(f32::EPSILON)
    }

    /// True when `y` is inside the visible plot region.
    pub(crate) fn is_y_visible(&self, y: f32) -> bool {
        y.is_finite() && y >= self.region.y && y <= self.region.y + self.region.height
    }
}

/// Pair of chart coordinate transforms shared by overlay draw calls.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ChartMapping<X, Y> {
    pub time_to_x: X,
    pub price_to_y: Y,
}

impl<X, Y> ChartMapping<X, Y>
where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    pub(crate) fn new(time_to_x: X, price_to_y: Y) -> Self {
        Self {
            time_to_x,
            price_to_y,
        }
    }

    pub(crate) fn x(&self, time: u64) -> f32 {
        (self.time_to_x)(time)
    }

    pub(crate) fn y(&self, price: Price) -> f32 {
        (self.price_to_y)(price)
    }

    pub(crate) fn y_f64(&self, price: f64) -> f32 {
        (self.price_to_y)(Price::from_f64(price))
    }
}

/// Aligns a timestamp to the start of its session for a fixed anchor interval.
pub(crate) fn align_session_start(timestamp: u64, interval_ms: u64) -> u64 {
    if interval_ms == 7 * 24 * 60 * 60_000 {
        // Unix epoch was a Thursday; shift by three days so weekly profiles
        // open on Monday 00:00 UTC.
        const MONDAY_SHIFT: u64 = 3 * 24 * 60 * 60_000;
        return (timestamp.saturating_add(MONDAY_SHIFT) / interval_ms * interval_ms)
            .saturating_sub(MONDAY_SHIFT);
    }
    timestamp / interval_ms * interval_ms
}

#[cfg(test)]
mod tests {
    use super::*;
    use exchange::unit::Price;
    use iced::{Point, Size};

    #[test]
    fn align_session_start_opens_weekly_sessions_on_monday() {
        const DAY: u64 = 24 * 60 * 60_000;
        const WEEK: u64 = 7 * DAY;
        // 1970-01-01 was a Thursday; Monday 1970-01-05 is day 4.
        let monday_noon = 4 * DAY + 12 * 60 * 60_000;
        let wednesday_noon = 6 * DAY + 12 * 60 * 60_000;
        assert_eq!(align_session_start(monday_noon, WEEK), 4 * DAY);
        assert_eq!(align_session_start(wednesday_noon, WEEK), 4 * DAY);
        assert_eq!(align_session_start(wednesday_noon, DAY), 6 * DAY);
    }

    #[test]
    fn viewport_converts_screen_widths_and_clips_y_to_the_plot() {
        let viewport = OverlayViewport::new(
            Rectangle::new(Point::new(10.0, 20.0), Size::new(100.0, 50.0)),
            2.0,
        );
        assert_eq!(viewport.screen_width_to_world(10.0), 5.0);
        assert!(viewport.is_y_visible(20.0));
        assert!(viewport.is_y_visible(70.0));
        assert!(!viewport.is_y_visible(70.1));
        assert!(!viewport.is_y_visible(f32::NAN));
    }

    #[test]
    fn chart_mapping_forwards_time_and_price_transforms() {
        let mapping = ChartMapping::new(
            |time| time as f32 * 2.0,
            |price| price.to_f64() as f32 + 1.0,
        );
        assert_eq!(mapping.x(3), 6.0);
        assert_eq!(mapping.y(Price::from_f64(2.0)), 3.0);
        assert_eq!(mapping.y_f64(2.0), 3.0);
    }
}
