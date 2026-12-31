use exchange::{
    Ticker, TickerStats,
    adapter::{Exchange, MarketKind, Venue},
    unit::{MinTicksize, price::Price},
};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

pub fn default_favorited_tickers() -> Vec<Ticker> {
    vec![
        Ticker::new("BTCUSDT", Exchange::BinanceLinear),
        Ticker::new("ETHUSDT", Exchange::BinanceLinear),
        Ticker::new("SOLUSDT", Exchange::BinanceLinear),
    ]
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    #[serde(default = "default_favorited_tickers")]
    pub favorited_tickers: Vec<Ticker>,
    pub show_favorites: bool,
    pub selected_sort_option: SortOptions,
    pub selected_exchanges: Vec<Venue>,
    pub selected_markets: Vec<MarketKind>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            favorited_tickers: default_favorited_tickers(),
            show_favorites: false,
            selected_sort_option: SortOptions::VolumeDesc,
            selected_exchanges: Venue::ALL.to_vec(),
            selected_markets: MarketKind::ALL.into_iter().collect(),
        }
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
pub enum SortOptions {
    #[default]
    VolumeAsc,
    VolumeDesc,
    ChangeAsc,
    ChangeDesc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PriceChange {
    Increased,
    Decreased,
}

#[derive(Clone, Copy)]
pub struct TickerRowData {
    pub exchange: Exchange,
    pub ticker: Ticker,
    pub stats: TickerStats,
    pub previous_stats: Option<TickerStats>,
    pub is_favorited: bool,
}

#[derive(Clone)]
pub struct TickerDisplayData {
    pub display_ticker: String,
    pub daily_change_pct: String,
    pub volume_display: String,
    pub mark_price_display: Option<String>,
    pub price_unchanged_part: Option<String>,
    pub price_changed_part: Option<String>,
    pub price_change: Option<PriceChange>,
    pub card_color_alpha: f32,
}

pub fn compare_ticker_rows_by_sort(
    a: &TickerRowData,
    b: &TickerRowData,
    selected_sort_option: SortOptions,
) -> Ordering {
    match selected_sort_option {
        SortOptions::VolumeDesc => b.stats.daily_volume.cmp(&a.stats.daily_volume),
        SortOptions::VolumeAsc => a.stats.daily_volume.cmp(&b.stats.daily_volume),
        SortOptions::ChangeDesc => b.stats.daily_price_chg.total_cmp(&a.stats.daily_price_chg),
        SortOptions::ChangeAsc => a.stats.daily_price_chg.total_cmp(&b.stats.daily_price_chg),
    }
}

/// Rank for search matching (lower = better).
///
/// Bucket match kind first, then apply selected sort as the primary tiebreaker:
/// exact > prefix > suffix > substring > (no match)
///
/// Length is only used as a last-resort tiebreak (after sort), to avoid
/// "shortest label wins" outcomes for queries like "USDTP".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchRank {
    pub bucket: u8,
    pub pos: u16,
    pub len: u16,
}

/// Calculates a search rank for matching (lower = better match).
pub fn calc_search_rank(ticker: &Ticker, query: &str) -> Option<SearchRank> {
    if query.is_empty() {
        return Some(SearchRank {
            bucket: 0,
            pos: 0,
            len: 0,
        });
    }

    let (mut display_str, _) = ticker.display_symbol_and_type();
    let (mut raw_str, _) = ticker.to_full_symbol_and_type();

    display_str = display_str.to_uppercase();
    raw_str = raw_str.to_uppercase();

    let suffix = market_suffix(ticker.market_type());
    let is_perp = !suffix.is_empty();

    let display_suffixed = format!("{display_str}{suffix}");
    let raw_suffixed = format!("{raw_str}{suffix}");

    // For perps: do NOT allow "exact match" on the unsuffixed candidates, since the UI
    // label is effectively suffixed (e.g., "...P") and unsuffixed exact hits are misleading.
    let score_candidate = |cand: &str, allow_exact: bool| -> Option<SearchRank> {
        let (bucket, pos) = if allow_exact && cand == query {
            (0_u8, 0_usize) // exact
        } else if cand.starts_with(query) {
            (1_u8, 0_usize) // prefix
        } else if cand.ends_with(query) {
            (2_u8, 0_usize) // suffix
        } else if let Some(p) = cand.find(query) {
            (3_u8, p) // substring
        } else {
            return None;
        };

        Some(SearchRank {
            bucket,
            pos: (pos.min(u16::MAX as usize)) as u16,
            len: (cand.len().min(u16::MAX as usize)) as u16,
        })
    };

    let mut best: Option<SearchRank> = None;

    // consider both "display" and "raw" representations, but with
    // explicit match-kind bucketing + a perp exact-match rule.
    for (cand, allow_exact) in [
        (display_str.as_str(), !is_perp),
        (display_suffixed.as_str(), true),
        (raw_str.as_str(), !is_perp),
        (raw_suffixed.as_str(), true),
    ] {
        let Some(rank) = score_candidate(cand, allow_exact) else {
            continue;
        };

        best = Some(match best {
            None => rank,
            Some(cur) => {
                // Lower bucket wins; then earlier position; then shorter candidate.
                if (rank.bucket, rank.pos, rank.len) < (cur.bucket, cur.pos, cur.len) {
                    rank
                } else {
                    cur
                }
            }
        });
    }

    best
}

pub fn market_suffix(market: MarketKind) -> &'static str {
    match market {
        MarketKind::Spot => "",
        MarketKind::LinearPerps | MarketKind::InversePerps => "P",
    }
}

pub fn venue_label(venue: Venue) -> &'static str {
    match venue {
        Venue::Bybit => "Bybit",
        Venue::Binance => "Binance",
        Venue::Hyperliquid => "Hyperliquid",
        Venue::Okex => "OKX",
        Venue::Mexc => "MEXC",
    }
}

pub fn venue_lower(venue: Venue) -> &'static str {
    match venue {
        Venue::Bybit => "bybit",
        Venue::Binance => "binance",
        Venue::Hyperliquid => "hyperliquid",
        Venue::Okex => "okx",
        Venue::Mexc => "mexc",
    }
}

/// Returns the known display name and its lowercase search key for a ticker
/// symbol. The lookup runs once when the market catalog is indexed.
pub fn known_asset_names(ticker: &Ticker) -> Option<(&'static str, &'static str)> {
    let (display, _) = ticker.display_symbol_and_type();
    let upper = display.to_ascii_uppercase();
    let trimmed = upper
        .trim_end_matches(|character: char| {
            character.is_ascii_digit() || matches!(character, '.' | '_' | '-' | '/' | ':')
        })
        .trim_end_matches("PERP");
    let mut base = trimmed;
    for suffix in ["USDT", "USDC", "BUSD", "USD"] {
        if let Some(stripped) = base.strip_suffix(suffix)
            && !stripped.is_empty()
        {
            base = stripped;
            break;
        }
    }
    asset_names_for_symbol(base)
}

pub fn known_asset_name(ticker: &Ticker) -> Option<&'static str> {
    known_asset_names(ticker).map(|(name, _)| name)
}

fn asset_names_for_symbol(symbol: &str) -> Option<(&'static str, &'static str)> {
    Some(match symbol {
        "BTC" => ("Bitcoin", "bitcoin"),
        "ETH" => ("Ethereum", "ethereum"),
        "SOL" => ("Solana", "solana"),
        "XRP" => ("XRP", "xrp"),
        "BNB" => ("BNB", "bnb"),
        "ADA" => ("Cardano", "cardano"),
        "DOGE" => ("Dogecoin", "dogecoin"),
        "AVAX" => ("Avalanche", "avalanche"),
        "LINK" => ("Chainlink", "chainlink"),
        "SUI" => ("Sui", "sui"),
        "ARB" => ("Arbitrum", "arbitrum"),
        "OP" => ("Optimism", "optimism"),
        "MATIC" => ("Polygon", "polygon"),
        "DOT" => ("Polkadot", "polkadot"),
        "LTC" => ("Litecoin", "litecoin"),
        "TRX" => ("TRON", "tron"),
        "TON" => ("Toncoin", "toncoin"),
        "SHIB" => ("Shiba Inu", "shiba inu"),
        "ATOM" => ("Cosmos", "cosmos"),
        "NEAR" => ("NEAR", "near"),
        "APT" => ("Aptos", "aptos"),
        "FIL" => ("Filecoin", "filecoin"),
        "UNI" => ("Uniswap", "uniswap"),
        "AAVE" => ("Aave", "aave"),
        "INJ" => ("Injective", "injective"),
        "SEI" => ("Sei", "sei"),
        "TIA" => ("Celestia", "celestia"),
        "PEPE" => ("Pepe", "pepe"),
        "WIF" => ("dogwifhat", "dogwifhat"),
        "ENA" => ("Ethena", "ethena"),
        "ONDO" => ("Ondo", "ondo"),
        "HYPE" => ("Hyperliquid", "hyperliquid"),
        _ => return None,
    })
}

pub fn compute_display_data(
    ticker: &Ticker,
    stats: &TickerStats,
    previous_price: Option<Price>,
    precision: Option<MinTicksize>,
) -> TickerDisplayData {
    let (display_ticker, _market) = ticker.display_symbol_and_type();

    let current_price = stats.mark_price;
    let current_price_display = price_to_display_string(current_price, precision);
    let price_parts = previous_price
        .and_then(|prev_price| split_price_changes(prev_price, current_price, precision))
        .or_else(|| {
            current_price_display
                .clone()
                .map(|price| (price, String::new(), None))
        });

    let (price_unchanged_part, price_changed_part, price_change) = price_parts
        .map(|(unchanged, changed, change)| (Some(unchanged), Some(changed), change))
        .unwrap_or((None, None, None));

    TickerDisplayData {
        display_ticker,
        daily_change_pct: super::util::pct_change(stats.daily_price_chg),
        volume_display: super::util::currency_abbr(stats.daily_volume.to_f32_lossy()),
        mark_price_display: current_price_display,
        price_unchanged_part,
        price_changed_part,
        price_change,
        card_color_alpha: { (stats.daily_price_chg / 8.0).clamp(-1.0, 1.0) },
    }
}

fn split_price_changes(
    previous_price: Price,
    current_price: Price,
    precision: Option<MinTicksize>,
) -> Option<(String, String, Option<PriceChange>)> {
    let curr_str = price_to_display_string(current_price, precision)?;

    if previous_price == current_price {
        return Some((curr_str, String::new(), None));
    }

    let prev_str = price_to_display_string(previous_price, precision)?;

    if prev_str == curr_str {
        return Some((curr_str, String::new(), None));
    }

    let direction = Some(if current_price > previous_price {
        PriceChange::Increased
    } else {
        PriceChange::Decreased
    });

    let split_index = prev_str
        .bytes()
        .zip(curr_str.bytes())
        .position(|(prev, curr)| prev != curr)
        .unwrap_or_else(|| prev_str.len().min(curr_str.len()));

    let unchanged_part = curr_str[..split_index].to_string();
    let changed_part = curr_str[split_index..].to_string();

    Some((unchanged_part, changed_part, direction))
}

fn price_to_display_string(price: Price, precision: Option<MinTicksize>) -> Option<String> {
    precision.map(|precision| price.to_string(precision))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_favorite_binance_linear_majors() {
        assert_eq!(
            Settings::default().favorited_tickers,
            vec![
                Ticker::new("BTCUSDT", Exchange::BinanceLinear),
                Ticker::new("ETHUSDT", Exchange::BinanceLinear),
                Ticker::new("SOLUSDT", Exchange::BinanceLinear),
            ]
        );
    }

    #[test]
    fn explicit_empty_favorites_deserialize_as_empty_and_missing_field_uses_default() {
        let explicit_empty = r#"{
            "favorited_tickers": [],
            "show_favorites": false,
            "selected_sort_option": "VolumeDesc",
            "selected_exchanges": ["Binance"],
            "selected_markets": ["LinearPerps"]
        }"#;
        let parsed: Settings = serde_json::from_str(explicit_empty).unwrap();
        assert!(parsed.favorited_tickers.is_empty());

        let omitted = r#"{
            "show_favorites": false,
            "selected_sort_option": "VolumeDesc",
            "selected_exchanges": ["Binance"],
            "selected_markets": ["LinearPerps"]
        }"#;
        let parsed: Settings = serde_json::from_str(omitted).unwrap();
        assert_eq!(parsed.favorited_tickers, default_favorited_tickers());
    }
}
