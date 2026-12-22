//! Characterization and invariant tests for the public market-data contracts of
//! `flowsurface-exchange`.
//!
//! These tests use only the public API and deterministic seeds so they can act as a
//! regression baseline while `Depth`, `LocalDepthCache`, and the unit types are refactored.

use std::collections::BTreeMap;

use flowsurface_exchange::adapter::Exchange;
use flowsurface_exchange::depth::{DeOrder, Depth, DepthPayload, DepthUpdate, LocalDepthCache};
use flowsurface_exchange::unit::{MinTicksize, Price, Qty, QtyNormalization, RawQtyUnit};
use flowsurface_exchange::{Kline, Ticker, TickerInfo, Timeframe, Trade, UnixMs, Volume};

fn order(price: f64, qty: f64) -> DeOrder {
    DeOrder { price, qty }
}

fn payload(
    last_update_id: u64,
    time_ms: u64,
    bids: &[(f64, f64)],
    asks: &[(f64, f64)],
) -> DepthPayload {
    DepthPayload {
        last_update_id,
        time: UnixMs::new(time_ms),
        bids: bids.iter().map(|&(price, qty)| order(price, qty)).collect(),
        asks: asks.iter().map(|&(price, qty)| order(price, qty)).collect(),
    }
}

fn snapshot(payload: DepthPayload) -> DepthUpdate {
    DepthUpdate::Snapshot(payload)
}

fn diff(payload: DepthPayload) -> DepthUpdate {
    DepthUpdate::Diff(payload)
}

fn clone_payload(source: &DepthPayload) -> DepthPayload {
    DepthPayload {
        last_update_id: source.last_update_id,
        time: source.time,
        bids: source.bids.clone(),
        asks: source.asks.clone(),
    }
}

fn clone_update(update: &DepthUpdate) -> DepthUpdate {
    match update {
        DepthUpdate::Snapshot(payload) => DepthUpdate::Snapshot(clone_payload(payload)),
        DepthUpdate::Diff(payload) => DepthUpdate::Diff(clone_payload(payload)),
    }
}

fn book_units(book: &BTreeMap<Price, Qty>) -> Vec<(i64, i64)> {
    book.iter()
        .map(|(price, qty)| (price.units, qty.units))
        .collect()
}

fn side_units(book: &BTreeMap<Price, Qty>) -> Vec<i64> {
    book.keys().map(|price| price.units).collect()
}

fn assert_no_zero_qty(book: &BTreeMap<Price, Qty>) {
    assert!(
        book.values().all(|qty| !qty.is_zero()),
        "zero-quantity levels must never be stored"
    );
}

fn ticker_info(exchange: Exchange, contract_size: Option<f32>) -> TickerInfo {
    TickerInfo::new(Ticker::new("BTCUSDT", exchange), 0.1, 0.001, contract_size)
}

fn seed_book(tick: MinTicksize) -> LocalDepthCache {
    let mut cache = LocalDepthCache::default();
    cache.update(
        snapshot(payload(
            10,
            1_000,
            &[(99.0, 5.0), (100.0, 2.0)],
            &[(101.0, 1.0), (102.0, 4.0)],
        )),
        tick,
    );
    cache
}

#[test]
fn snapshot_replaces_both_sides_and_collapses_duplicate_prices() {
    let tick = MinTicksize::new(0);
    let mut cache = LocalDepthCache::default();

    cache.update(
        snapshot(payload(
            7,
            2_000,
            &[(99.0, 1.0), (100.0, 2.0), (100.0, 3.0)],
            &[(101.0, 4.0), (101.0, 1.5), (102.0, 2.0)],
        )),
        tick,
    );

    assert_eq!(cache.last_update_id, 7);
    assert_eq!(cache.time, UnixMs::new(2_000));
    assert_eq!(
        book_units(&cache.depth.bids),
        vec![
            (Price::from_f64(99.0).units, Qty::from_f64(1.0).units),
            (Price::from_f64(100.0).units, Qty::from_f64(3.0).units),
        ],
        "duplicate bid price keeps the last quantity"
    );
    assert_eq!(
        book_units(&cache.depth.asks),
        vec![
            (Price::from_f64(101.0).units, Qty::from_f64(1.5).units),
            (Price::from_f64(102.0).units, Qty::from_f64(2.0).units),
        ],
        "duplicate ask price keeps the last quantity"
    );
    assert_eq!(
        cache.depth.mid_price(),
        Some(Price::from_f64(100.5)),
        "mid price is the average of best bid and best ask"
    );

    // A new snapshot replaces the book; it never merges with old levels.
    cache.update(
        snapshot(payload(8, 2_100, &[(98.0, 9.0)], &[(104.0, 3.0)])),
        tick,
    );
    assert_eq!(
        book_units(&cache.depth.bids),
        vec![(Price::from_f64(98.0).units, Qty::from_f64(9.0).units)]
    );
    assert_eq!(
        book_units(&cache.depth.asks),
        vec![(Price::from_f64(104.0).units, Qty::from_f64(3.0).units)]
    );

    // Characterization: snapshot replacement stores zero-quantity orders verbatim.
    cache.update(snapshot(payload(9, 2_200, &[(97.0, 0.0)], &[])), tick);
    assert_eq!(
        book_units(&cache.depth.bids),
        vec![(Price::from_f64(97.0).units, 0)],
        "snapshot path keeps zero-quantity levels"
    );
    // A diff update with zero quantity removes the stored level.
    cache.update(diff(payload(10, 2_300, &[(97.0, 0.0)], &[])), tick);
    assert!(cache.depth.bids.is_empty());
}

#[test]
fn diff_inserts_updates_and_deletes_zero_quantity_levels() {
    let tick = MinTicksize::new(-1); // 0.1
    let mut cache = seed_book(tick);

    cache.update(
        diff(payload(
            11,
            1_100,
            &[(100.0, 0.0), (98.5, 7.0), (100.0, 0.0)],
            &[(101.0, 3.0), (101.5, 0.0)],
        )),
        tick,
    );

    assert_eq!(cache.last_update_id, 11);
    assert_eq!(cache.time, UnixMs::new(1_100));
    assert_eq!(
        book_units(&cache.depth.bids),
        vec![
            (Price::from_f64(98.5).units, Qty::from_f64(7.0).units),
            (Price::from_f64(99.0).units, Qty::from_f64(5.0).units),
        ],
        "zero quantity deletes the level, new prices are inserted in order"
    );
    assert_eq!(
        book_units(&cache.depth.asks),
        vec![
            (Price::from_f64(101.0).units, Qty::from_f64(3.0).units),
            (Price::from_f64(102.0).units, Qty::from_f64(4.0).units),
        ],
        "existing quantity is replaced by the absolute diff quantity"
    );
    assert_no_zero_qty(&cache.depth.bids);
    assert_no_zero_qty(&cache.depth.asks);

    // Deleting a missing price is a no-op.
    cache.update(
        diff(payload(12, 1_200, &[(97.0, 0.0)], &[(105.0, 0.0)])),
        tick,
    );
    assert_eq!(
        book_units(&cache.depth.bids),
        vec![
            (Price::from_f64(98.5).units, Qty::from_f64(7.0).units),
            (Price::from_f64(99.0).units, Qty::from_f64(5.0).units),
        ]
    );
    assert_eq!(cache.depth.asks.len(), 2);
}

#[test]
fn prices_round_to_min_tick_and_duplicates_after_rounding_collapse() {
    let tick = MinTicksize::new(-1); // 0.1
    let unit = Price::min_tick_units(tick);
    let mut cache = LocalDepthCache::default();

    cache.update(
        snapshot(payload(
            1,
            500,
            &[(100.04, 1.0), (100.06, 2.0), (99.96, 3.0), (100.05, 4.0)],
            &[(101.04, 5.0), (101.06, 6.0)],
        )),
        tick,
    );

    for price in cache.depth.bids.keys().chain(cache.depth.asks.keys()) {
        assert_eq!(
            price.units % unit,
            0,
            "every stored price must be a multiple of the min tick"
        );
    }
    // 100.04 -> 100.0, 99.96 -> 100.0 (collision, last wins), 100.05 -> 100.1 (half away),
    // 100.06 -> 100.1 (last wins).
    assert_eq!(
        book_units(&cache.depth.bids),
        vec![
            (Price::from_f64(100.0).units, Qty::from_f64(3.0).units),
            (Price::from_f64(100.1).units, Qty::from_f64(4.0).units),
        ]
    );
    assert_eq!(
        book_units(&cache.depth.asks),
        vec![
            (Price::from_f64(101.0).units, Qty::from_f64(5.0).units),
            (Price::from_f64(101.1).units, Qty::from_f64(6.0).units),
        ]
    );

    // Diff updates are rounded with the same rule before insert/remove.
    cache.update(
        diff(payload(2, 600, &[(100.06, 0.0)], &[(101.06, 0.0)])),
        tick,
    );
    assert_eq!(
        book_units(&cache.depth.bids),
        vec![(Price::from_f64(100.0).units, Qty::from_f64(3.0).units)]
    );
    assert_eq!(
        book_units(&cache.depth.asks),
        vec![(Price::from_f64(101.0).units, Qty::from_f64(5.0).units)]
    );
}

#[test]
fn quantity_normalization_applies_to_snapshot_and_diff_updates() {
    let tick = MinTicksize::new(0);
    let linear = ticker_info(Exchange::BinanceLinear, None);
    let quote_norm = QtyNormalization::new(true, linear);
    let mut cache = LocalDepthCache::default();

    cache.update_with_qty_norm(
        snapshot(payload(1, 100, &[(100.0, 2.0)], &[(101.0, 1.0)])),
        tick,
        Some(quote_norm),
    );
    assert_eq!(
        cache
            .depth
            .bids
            .get(&Price::from_f64(100.0))
            .map(|qty| qty.to_f64()),
        Some(200.0),
        "quote-currency normalization multiplies base quantity by price"
    );
    assert_eq!(
        cache
            .depth
            .asks
            .get(&Price::from_f64(101.0))
            .map(|qty| qty.to_f64()),
        Some(101.0)
    );

    cache.update_with_qty_norm(
        diff(payload(2, 200, &[(100.0, 0.0)], &[(101.0, 1.5)])),
        tick,
        Some(quote_norm),
    );
    assert!(cache.depth.bids.is_empty());
    assert_eq!(
        cache
            .depth
            .asks
            .get(&Price::from_f64(101.0))
            .map(|qty| qty.to_f64()),
        Some(151.5)
    );
}

#[test]
fn qty_normalization_contracts_for_base_quote_and_contract_units() {
    let linear = ticker_info(Exchange::BinanceLinear, Some(10.0));
    let base = QtyNormalization::new(false, linear);
    let quote = QtyNormalization::new(true, linear);
    assert!((base.normalize(2.0, 100.0) - 20.0).abs() < 1e-9);
    assert!((quote.normalize(2.0, 100.0) - 2000.0).abs() < 1e-9);

    let contracts = QtyNormalization::with_raw_qty_unit(false, linear, RawQtyUnit::Contracts);
    assert!((contracts.normalize(3.0, 50.0) - 30.0).abs() < 1e-9);
    let contract_quote = QtyNormalization::with_raw_qty_unit(true, linear, RawQtyUnit::Contracts);
    assert!((contract_quote.normalize(3.0, 50.0) - 1500.0).abs() < 1e-9);

    let raw_quote = QtyNormalization::with_raw_qty_unit(false, linear, RawQtyUnit::Quote);
    assert!((raw_quote.normalize(500.0, 50.0) - 10.0).abs() < 1e-9);

    let inverse = QtyNormalization::new(false, ticker_info(Exchange::BinanceInverse, None));
    assert!((inverse.normalize(7.0, 100.0) - 7.0).abs() < 1e-9);
    let inverse_quote = QtyNormalization::new(true, ticker_info(Exchange::BinanceInverse, None));
    assert!((inverse_quote.normalize(7.0, 100.0) - 7.0).abs() < 1e-9);
}

#[test]
fn stale_and_duplicate_updates_follow_last_applied_order() {
    let tick = MinTicksize::new(0);
    let mut cache = LocalDepthCache::default();
    cache.update(
        snapshot(payload(
            10,
            1_000,
            &[(100.0, 2.0), (99.0, 1.0)],
            &[(101.0, 1.0)],
        )),
        tick,
    );

    let newer = diff(payload(
        12,
        1_200,
        &[(100.0, 7.0), (99.0, 0.0)],
        &[(101.0, 2.0)],
    ));
    cache.update(clone_update(&newer), tick);
    assert_eq!(
        book_units(&cache.depth.bids),
        vec![(Price::from_f64(100.0).units, Qty::from_f64(7.0).units)]
    );
    assert_eq!(cache.last_update_id, 12);

    // LocalDepthCache performs no sequence checking: an older update is still applied.
    let stale = diff(payload(
        9,
        900,
        &[(100.0, 3.0), (98.0, 4.0)],
        &[(101.0, 5.0)],
    ));
    cache.update(stale, tick);
    assert_eq!(cache.last_update_id, 9);
    assert_eq!(cache.time, UnixMs::new(900));
    assert_eq!(
        book_units(&cache.depth.bids),
        vec![
            (Price::from_f64(98.0).units, Qty::from_f64(4.0).units),
            (Price::from_f64(100.0).units, Qty::from_f64(3.0).units),
        ],
        "stale diff overwrites the book; sequence checks belong to the venue adapter"
    );

    // Applying the same absolute diff twice is idempotent (quantities are not additive).
    let repeated = diff(payload(13, 1_300, &[(100.0, 6.0)], &[(101.0, 1.0)]));
    cache.update(clone_update(&repeated), tick);
    let once = book_units(&cache.depth.bids);
    cache.update(repeated, tick);
    assert_eq!(book_units(&cache.depth.bids), once);
    assert_eq!(cache.last_update_id, 13);
}

#[test]
fn mid_price_requires_both_sides() {
    let tick = MinTicksize::new(0);
    let mut cache = LocalDepthCache::default();
    assert_eq!(cache.depth.mid_price(), None);

    cache.update(snapshot(payload(1, 100, &[(100.0, 2.0)], &[])), tick);
    assert_eq!(
        cache.depth.mid_price(),
        None,
        "one-sided bid book has no mid"
    );

    cache.update(snapshot(payload(2, 200, &[], &[(101.0, 1.0)])), tick);
    assert_eq!(
        cache.depth.mid_price(),
        None,
        "one-sided ask book has no mid"
    );

    cache.update(
        snapshot(payload(3, 300, &[(100.0, 2.0)], &[(101.0, 1.0)])),
        tick,
    );
    assert_eq!(cache.depth.mid_price(), Some(Price::from_f64(100.5)));

    // Emptying the bid side through a zero-quantity diff removes the mid price again.
    cache.update(diff(payload(4, 400, &[(100.0, 0.0)], &[])), tick);
    assert_eq!(cache.depth.mid_price(), None);
}

#[test]
fn timeframe_contracts_round_trip_and_reject_unknown_values() {
    let expected = [
        (Timeframe::MS100, 100, "100ms"),
        (Timeframe::MS200, 200, "200ms"),
        (Timeframe::MS300, 300, "300ms"),
        (Timeframe::MS500, 500, "500ms"),
        (Timeframe::MS1000, 1_000, "1s"),
        (Timeframe::M1, 60_000, "1m"),
        (Timeframe::M3, 180_000, "3m"),
        (Timeframe::M5, 300_000, "5m"),
        (Timeframe::M15, 900_000, "15m"),
        (Timeframe::M30, 1_800_000, "30m"),
        (Timeframe::H1, 3_600_000, "1h"),
        (Timeframe::H2, 7_200_000, "2h"),
        (Timeframe::H4, 14_400_000, "4h"),
        (Timeframe::H12, 43_200_000, "12h"),
        (Timeframe::D1, 86_400_000, "1d"),
    ];
    for (timeframe, milliseconds, display) in expected {
        assert_eq!(timeframe.to_milliseconds(), milliseconds);
        assert_eq!(Timeframe::try_from(milliseconds), Ok(timeframe));
        assert_eq!(timeframe.to_string(), display);
        assert_eq!(u64::from(timeframe), milliseconds);
        assert_eq!(f32::from(timeframe), milliseconds as f32);
        let json = serde_json::to_string(&timeframe).expect("serialize timeframe");
        assert_eq!(
            serde_json::from_str::<Timeframe>(&json).expect("deserialize timeframe"),
            timeframe
        );
    }

    assert_eq!(Timeframe::M1.to_minutes(), 1);
    assert_eq!(Timeframe::D1.to_minutes(), 1_440);
    assert_eq!(Timeframe::KLINE.len(), 10);
    assert_eq!(Timeframe::HEATMAP.len(), 6);
    for invalid in [0, 1, 99, 1_001, 60_001, 86_400_001] {
        assert_eq!(
            Timeframe::try_from(invalid),
            Err(flowsurface_exchange::InvalidTimeframe(invalid))
        );
    }
    assert!(
        Timeframe::try_from(0)
            .unwrap_err()
            .to_string()
            .contains('0')
    );
}

#[test]
fn kline_rounds_ohlc_to_min_tick_and_volume_tracks_direction() {
    let tick = MinTicksize::new(-1); // 0.1
    let volume = Volume::BuySell(Qty::from_f64(3.0), Qty::from_f64(1.0));
    let kline = Kline::new(1_000u64, 100.04, 100.06, 99.96, 100.05, volume, tick);

    assert_eq!(kline.time, UnixMs::new(1_000));
    assert_eq!(kline.open, Price::from_f64(100.0));
    assert_eq!(kline.high, Price::from_f64(100.1));
    assert_eq!(kline.low, Price::from_f64(100.0));
    assert_eq!(kline.close, Price::from_f64(100.1));

    let kline_json = serde_json::to_string(&kline).expect("serialize kline");
    assert_eq!(
        serde_json::from_str::<Kline>(&kline_json).expect("deserialize kline"),
        kline
    );

    assert_eq!(volume.total(), Qty::from_f64(4.0));
    assert_eq!(volume.delta(), Qty::from_f64(2.0));
    assert_eq!(volume.buy_qty(), Some(Qty::from_f64(3.0)));
    assert_eq!(volume.sell_qty(), Some(Qty::from_f64(1.0)));
    assert!(volume.is_directional());

    let mut accumulated = Volume::empty_buy_sell();
    accumulated = accumulated.add_trade_qty(false, Qty::from_f64(2.5));
    accumulated = accumulated.add_trade_qty(true, Qty::from_f64(1.0));
    assert_eq!(accumulated.total(), Qty::from_f64(3.5));
    assert_eq!(accumulated.delta(), Qty::from_f64(1.5));

    let total_only = Volume::TotalOnly(Qty::from_f64(4.0));
    assert_eq!(total_only.total(), Qty::from_f64(4.0));
    assert_eq!(total_only.buy_qty(), None);
    assert_eq!(total_only.sell_qty(), None);
    assert_eq!(total_only.delta(), Qty::ZERO);
    assert!(!total_only.is_directional());
    let updated_total = total_only.add_trade_qty(true, Qty::from_f64(2.0));
    assert_eq!(updated_total, Volume::TotalOnly(Qty::from_f64(6.0)));
    assert_eq!(Volume::empty_total().total(), Qty::ZERO);
    assert_eq!(
        Volume::empty_buy_sell(),
        Volume::BuySell(Qty::ZERO, Qty::ZERO)
    );
}

#[test]
fn trade_serialization_round_trip_preserves_fields() {
    let trade = Trade {
        id: Some(42),
        time: UnixMs::new(1_700_000_000_123),
        is_sell: true,
        price: Price::from_f64(123.45),
        qty: Qty::from_f64(0.125),
    };
    let json = serde_json::to_string(&trade).expect("serialize trade");
    let decoded: Trade = serde_json::from_str(&json).expect("deserialize trade");
    assert_eq!(decoded.id, trade.id);
    assert_eq!(decoded.time, trade.time);
    assert_eq!(decoded.is_sell, trade.is_sell);
    assert_eq!(decoded.price, trade.price);
    assert_eq!(decoded.qty, trade.qty);

    // `id` is optional and defaults to None when the field is missing.
    let legacy: Trade = serde_json::from_str(
        r#"{"time":10,"is_sell":false,"price":{"units":1000000000000},"qty":{"units":100000000}}"#,
    )
    .expect("deserialize trade without id");
    assert_eq!(legacy.id, None);
    assert_eq!(legacy.time, UnixMs::new(10));

    let price_contract: Price = serde_json::from_str(r#"{"units":1000000000000}"#).unwrap();
    assert_eq!(price_contract, Price::from_f64(10.0));
    assert_eq!(Price::from_units(1_000_000_000_000), Price::from_f64(10.0));
}

/// Small deterministic PRNG for repeatable stress sequences (xorshift64).
struct XorShift64(u64);

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next_u64(&mut self) -> u64 {
        let mut value = self.0;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.0 = value;
        value
    }

    fn range(&mut self, upper: u64) -> u64 {
        self.next_u64() % upper
    }
}

fn apply_reference(reference: &mut Depth, update: &DepthUpdate, tick: MinTicksize) {
    match update {
        DepthUpdate::Snapshot(payload) => {
            // Snapshot replacement stores every order verbatim (including zero quantities).
            reference.bids = payload
                .bids
                .iter()
                .map(|entry| {
                    (
                        Price::from_f64(entry.price).round_to_min_tick(tick),
                        Qty::from_f64(entry.qty),
                    )
                })
                .collect();
            reference.asks = payload
                .asks
                .iter()
                .map(|entry| {
                    (
                        Price::from_f64(entry.price).round_to_min_tick(tick),
                        Qty::from_f64(entry.qty),
                    )
                })
                .collect();
        }
        DepthUpdate::Diff(payload) => {
            for (side, orders) in [
                (&mut reference.bids, &payload.bids),
                (&mut reference.asks, &payload.asks),
            ] {
                for entry in orders.iter() {
                    let price = Price::from_f64(entry.price).round_to_min_tick(tick);
                    let qty = Qty::from_f64(entry.qty);
                    if qty.is_zero() {
                        side.remove(&price);
                    } else {
                        side.insert(price, qty);
                    }
                }
            }
        }
    }
}

fn reference_mid_price(depth: &Depth) -> Option<Price> {
    match (depth.asks.first_key_value(), depth.bids.last_key_value()) {
        (Some((ask, _)), Some((bid, _))) => {
            Some(Price::from_units((ask.units + bid.units).div_euclid(2)))
        }
        _ => None,
    }
}

fn seeded_levels(
    rng: &mut XorShift64,
    count: usize,
    low_cents: u64,
    span_cents: u64,
    with_zero: bool,
) -> Vec<(f64, f64)> {
    let mut levels = Vec::with_capacity(count);
    for _ in 0..count {
        let cents = low_cents + rng.range(span_cents);
        let price = 100.0 + cents as f64 * 0.01;
        let qty = if with_zero && rng.range(7) == 0 {
            0.0
        } else {
            0.01 + (rng.range(500) as f64) * 0.25
        };
        levels.push((price, qty));
    }
    levels
}

#[test]
fn seeded_depth_update_sequences_match_reference_model() {
    let tick = MinTicksize::new(-2); // 0.01
    let unit = Price::min_tick_units(tick);

    for seed in [
        0x1234_5678_9abc_def1u64,
        0x0bad_c0de_dead_beef,
        0xfeed_face_cafe_1234,
    ] {
        let mut rng = XorShift64::new(seed);
        let mut cache = LocalDepthCache::default();
        let mut reference = Depth::default();

        // Bid prices live in [100.00, 101.99]; ask prices live in [102.00, 103.99].
        // Snapshots never carry zero quantities here; diffs do (zero quantity deletes).
        let initial_bids = seeded_levels(&mut rng, 40, 0, 200, false);
        let initial_asks = seeded_levels(&mut rng, 40, 200, 200, false);
        let initial = snapshot(payload(1, 1_000, &initial_bids, &initial_asks));
        apply_reference(&mut reference, &initial, tick);
        cache.update(initial, tick);

        for step in 0..1_500u64 {
            let update = if step % 97 == 96 {
                let bid_levels = 20 + rng.range(60) as usize;
                let ask_levels = 20 + rng.range(60) as usize;
                let bids = seeded_levels(&mut rng, bid_levels, 0, 200, false);
                let asks = seeded_levels(&mut rng, ask_levels, 200, 200, false);
                snapshot(payload(step + 2, 1_000 + step * 10, &bids, &asks))
            } else {
                let count = 1 + rng.range(20) as usize;
                let bids = seeded_levels(&mut rng, count, 0, 200, true);
                let asks = seeded_levels(&mut rng, count, 200, 200, true);
                diff(payload(step + 2, 1_000 + step * 10, &bids, &asks))
            };

            apply_reference(&mut reference, &update, tick);
            cache.update(clone_update(&update), tick);

            assert_eq!(cache.last_update_id, step + 2, "seed {seed:#x} step {step}");
            assert_eq!(cache.time, UnixMs::new(1_000 + step * 10));
            assert_eq!(
                book_units(&cache.depth.bids),
                book_units(&reference.bids),
                "bid book mismatch for seed {seed:#x} step {step}"
            );
            assert_eq!(
                book_units(&cache.depth.asks),
                book_units(&reference.asks),
                "ask book mismatch for seed {seed:#x} step {step}"
            );
            assert_eq!(
                cache.depth.mid_price(),
                reference_mid_price(&reference),
                "mid price mismatch for seed {seed:#x} step {step}"
            );

            if step % 25 == 0 {
                assert_no_zero_qty(&cache.depth.bids);
                assert_no_zero_qty(&cache.depth.asks);
                for price in cache.depth.bids.keys().chain(cache.depth.asks.keys()) {
                    assert_eq!(price.units % unit, 0, "price must be tick-aligned");
                }
                let bid_prices = side_units(&cache.depth.bids);
                let ask_prices = side_units(&cache.depth.asks);
                assert!(bid_prices.windows(2).all(|pair| pair[0] < pair[1]));
                assert!(ask_prices.windows(2).all(|pair| pair[0] < pair[1]));
            }
        }
    }
}
