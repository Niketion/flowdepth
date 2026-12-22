//! Shared parsing of venue-specific kline interval strings into [`Timeframe`] values.
//!
//! Each venue uses a different short alias for the same interval (`"60"` on Bybit,
//! `"Min60"` on MEXC). The lookup helper is shared; the alias tables keep the
//! venue-specific wire rules explicit.

use crate::Timeframe;

/// Looks up `interval` in a fixed table of `(alias, timeframe)` pairs.
fn parse_interval_alias(interval: &str, alias_table: &[(&str, Timeframe)]) -> Option<Timeframe> {
    alias_table
        .iter()
        .find_map(|&(alias, timeframe)| (alias == interval).then_some(timeframe))
}

/// Bybit kline interval aliases: minutes as a decimal string, plus `"D"` and
/// `"1440"` for daily candles.
const BYBIT_KLINE_INTERVALS: &[(&str, Timeframe)] = &[
    ("1", Timeframe::M1),
    ("3", Timeframe::M3),
    ("5", Timeframe::M5),
    ("15", Timeframe::M15),
    ("30", Timeframe::M30),
    ("60", Timeframe::H1),
    ("120", Timeframe::H2),
    ("240", Timeframe::H4),
    ("720", Timeframe::H12),
    ("1440", Timeframe::D1),
    ("D", Timeframe::D1),
];

/// MEXC kline interval aliases such as `"Min15"`, `"Hour4"` and `"Day1"`.
const MEXC_KLINE_INTERVALS: &[(&str, Timeframe)] = &[
    ("Min1", Timeframe::M1),
    ("Min5", Timeframe::M5),
    ("Min15", Timeframe::M15),
    ("Min30", Timeframe::M30),
    ("Min60", Timeframe::H1),
    ("Hour4", Timeframe::H4),
    ("Day1", Timeframe::D1),
];

/// Maps a Bybit kline interval string to a [`Timeframe`].
pub(crate) fn bybit_interval(interval: &str) -> Option<Timeframe> {
    parse_interval_alias(interval, BYBIT_KLINE_INTERVALS)
}

/// Maps a MEXC kline interval string to a [`Timeframe`].
pub(crate) fn mexc_interval(interval: &str) -> Option<Timeframe> {
    parse_interval_alias(interval, MEXC_KLINE_INTERVALS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bybit_intervals_cover_every_kline_timeframe() {
        for timeframe in Timeframe::KLINE {
            let minutes = timeframe.to_minutes().to_string();
            assert_eq!(
                bybit_interval(&minutes),
                Some(timeframe),
                "minutes alias {minutes}"
            );
        }
        assert_eq!(bybit_interval("D"), Some(Timeframe::D1));
        assert_eq!(bybit_interval("1440"), Some(Timeframe::D1));
        assert_eq!(bybit_interval("60"), Some(Timeframe::H1));
    }

    #[test]
    fn bybit_intervals_reject_unknown_aliases() {
        for interval in ["", "0", "2", "60m", "d", "Day", "1m", " 1"] {
            assert_eq!(bybit_interval(interval), None, "alias {interval:?}");
        }
    }

    #[test]
    fn mexc_intervals_cover_supported_kline_timeframes() {
        let expected = [
            ("Min1", Timeframe::M1),
            ("Min5", Timeframe::M5),
            ("Min15", Timeframe::M15),
            ("Min30", Timeframe::M30),
            ("Min60", Timeframe::H1),
            ("Hour4", Timeframe::H4),
            ("Day1", Timeframe::D1),
        ];
        for (alias, timeframe) in expected {
            assert_eq!(mexc_interval(alias), Some(timeframe), "alias {alias}");
        }
    }

    #[test]
    fn mexc_intervals_reject_unknown_aliases() {
        for interval in ["", "1", "60", "1m", "min1", "Min3", "Hour1", "Day"] {
            assert_eq!(mexc_interval(interval), None, "alias {interval:?}");
        }
    }
}
