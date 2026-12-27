use super::coordinator::{
    CACHE_LOAD_MAX_ATTEMPTS, CACHE_LOAD_RETRY_BASE_MS, CACHE_LOAD_RETRY_MAX_MS, CacheLoadState,
};
use super::persistence::load_persistent_snapshots;
use super::*;
use crate::connector::persistent_cache::{
    CacheInvalidKind, CacheReadError, CacheRecord, CacheStorageError, GexHistoryCacheRead,
};
use data::chart::gex::{
    Config, GexExpiryFilter, GexFreshness, GexGammaSource, GexScenarioResolution, GexSignModel,
    GexSnapshot, calculate_gex_at,
};
use exchange::{
    Ticker, UnixMs,
    adapter::Exchange,
    options::{
        GexSource, OptionInstrument, OptionMarketPoint, OptionRight, OptionsProvider,
        OptionsUnderlying, RawOptionChainSnapshot, RawOptionContractSnapshot,
        derive::DeriveOptionInstrument,
        gex_monitor::{GexProxyHistoryPoint, GexProxyHistoryResponse},
        quantwheel::{QuantWheelGexSnapshot, QuantWheelQuota},
    },
};
use std::collections::VecDeque;
use std::sync::Arc;

fn coordinator() -> GexDataCoordinator {
    GexDataCoordinator::new(std::env::temp_dir().join(format!(
        "flowsurface-gex-test-{}.json",
        uuid::Uuid::new_v4()
    )))
}

fn instrument() -> OptionInstrument {
    OptionInstrument {
        instrument_name: "BTC-TEST".into(),
        underlying: OptionsUnderlying::Btc,
        expiration_timestamp: UnixMs::new(2_000_000_000_000),
        strike: 100_000.0,
        right: OptionRight::Call,
        contract_size: 1.0,
    }
}

fn snapshot(observed_at: UnixMs) -> RawOptionChainSnapshot {
    let instrument = instrument();
    RawOptionChainSnapshot {
        provider: OptionsProvider::Deribit,
        underlying: OptionsUnderlying::Btc,
        source_spot: 100_000.0,
        contracts: vec![RawOptionContractSnapshot {
            market: OptionMarketPoint {
                instrument_name: instrument.instrument_name.clone(),
                open_interest_underlying: 10.0,
                mark_iv_percent: 50.0,
                underlying_price: 100_000.0,
                interest_rate: 0.0,
                observed_at,
                native_gamma: None,
                native_gamma_observed_at: None,
            },
            instrument,
        }]
        .into(),
        observed_at,
    }
}

fn seed_instruments(coordinator: &mut GexDataCoordinator, now: UnixMs) {
    let key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
    let epoch = coordinator.persistence_epoch();
    coordinator.complete(
        GexFetchResult::Instruments {
            key,
            epoch,
            result: Ok(vec![instrument()]),
        },
        now,
    );
}

fn writer_test_guard() -> std::sync::MutexGuard<'static, ()> {
    super::persistence::GEX_WRITER_TEST_LOCK.lock().unwrap()
}

fn proxy_completion(
    epoch: u64,
    underlying: OptionsUnderlying,
    result: Result<GexProxyHistoryResponse, Arc<str>>,
) -> GexProxyFetchCompletion {
    GexProxyFetchCompletion {
        underlying,
        epoch,
        result,
    }
}

#[test]
fn consumers_and_inflight_deduplicate_fetches() {
    let now = UnixMs::new(1_800_000_000_000);
    let mut value = coordinator();
    assert!(value.due_fetches(now, true).is_empty());
    value.set_consumers([OptionsUnderlying::Btc, OptionsUnderlying::Btc]);
    assert_eq!(value.subscriber_count(OptionsUnderlying::Btc), 2);
    assert_eq!(value.due_fetches(now, true).len(), 1);
    assert!(value.due_fetches(now, true).is_empty());
    value.set_consumers([] as [OptionsUnderlying; 0]);
    assert!(
        value
            .due_fetches(now.saturating_add(INSTRUMENT_TTL_MS), true)
            .is_empty()
    );
}

#[test]
fn btc_and_eth_are_separate_and_offline_stops_polling() {
    let now = UnixMs::new(1_800_000_000_000);
    let mut value = coordinator();
    value.set_consumers([OptionsUnderlying::Btc, OptionsUnderlying::Eth]);
    assert!(value.due_fetches(now, false).is_empty());
    let due = value.due_fetches(now, true);
    assert_eq!(due.len(), 2);
    assert_ne!(due[0].key(), due[1].key());
}

#[test]
fn unsupported_market_never_creates_a_proxy_request() {
    let ticker = exchange::Ticker::new("XRPUSDT", exchange::adapter::Exchange::BinanceLinear);
    let mut value = coordinator();
    value.set_consumers(exchange::options::resolve_options_underlying(ticker));
    assert!(
        value
            .due_proxy_fetches(UnixMs::new(1_800_000_000_000), true)
            .is_empty()
    );
}

#[test]
fn sol_market_requests_its_own_chain_and_auxiliary_feeds() {
    let ticker = exchange::Ticker::new("SOLUSDT", exchange::adapter::Exchange::BinanceLinear);
    let mut value = coordinator();
    let now = UnixMs::new(1_800_000_000_000);
    value.set_consumers(exchange::options::resolve_options_underlying(ticker));
    assert_eq!(value.subscriber_count(OptionsUnderlying::Sol), 1);
    assert_eq!(value.subscriber_count(OptionsUnderlying::Btc), 0);
    let due = value.due_fetches(now, true);
    assert!(!due.is_empty());
    assert!(
        due.iter()
            .all(|request| request.key() == OptionsChainKey::deribit(OptionsUnderlying::Sol))
    );
    assert_eq!(
        value.due_proxy_fetches(now, true),
        vec![OptionsUnderlying::Sol]
    );
    assert_eq!(
        value.due_derive_instrument_fetches(now, true),
        vec![OptionsUnderlying::Sol]
    );
}

fn quantwheel_source(now: UnixMs) -> QuantWheelGexSnapshot {
    quantwheel_source_at(now, 400.0)
}

fn xaut_ticker() -> Ticker {
    Ticker::new("XAUTUSDT", Exchange::MexcLinear)
}

fn nq_ticker() -> Ticker {
    Ticker::new("NQZ26", Exchange::BybitLinear)
}

fn nas100_ticker() -> Ticker {
    Ticker::new("NAS100_USDT", Exchange::MexcLinear)
}

fn ndx_source_at(now: UnixMs, stock_price: f64) -> QuantWheelGexSnapshot {
    let mut source = quantwheel_source_at(now, stock_price);
    source.underlying = OptionsUnderlying::Ndx;
    source
}

fn quantwheel_source_at(now: UnixMs, stock_price: f64) -> QuantWheelGexSnapshot {
    QuantWheelGexSnapshot {
        provider: OptionsProvider::QuantWheel,
        underlying: OptionsUnderlying::Gld,
        stock_price,
        total_gex: 9_689.0,
        call_wall: Some(exchange::options::quantwheel::QuantWheelWall {
            strike: 410.0,
            gex: 1_000.0,
        }),
        put_wall: Some(exchange::options::quantwheel::QuantWheelWall {
            strike: 390.0,
            gex: -1_000.0,
        }),
        gamma_inflection: Some(402.0),
        levels: vec![exchange::options::quantwheel::QuantWheelGexLevel {
            strike: 405.0,
            call_gex: 11_413.0,
            put_gex: 1_724.0,
            net_gex: 9_689.0,
            call_open_interest: 2_075.0,
            put_open_interest: 254.0,
            cumulative_gex: 14_047.0,
        }],
        observed_at: now,
    }
}

#[test]
fn target_price_movement_does_not_remap_accepted_quantwheel_snapshot() {
    let now = UnixMs::new(1_800_000_000_000);
    let mut value = coordinator();
    value.set_consumers([GexSource::xaut_gld()]);
    assert!(!value.due_quantwheel_fetches(now, true).is_empty());
    value.complete_quantwheel(OptionsUnderlying::Gld, Ok(quantwheel_source(now)), now);

    let first = value
        .mapped_quantwheel(
            OptionsUnderlying::Gld,
            GexExpiryFilter::SevenDays,
            xaut_ticker(),
            4_000.0,
        )
        .expect("mapped snapshot");
    let moved = value
        .mapped_quantwheel(
            OptionsUnderlying::Gld,
            GexExpiryFilter::SevenDays,
            xaut_ticker(),
            4_100.0,
        )
        .expect("cached mapped snapshot");
    assert_eq!(first.strikes[0].strike, 4_050.0);
    assert_eq!(moved.strikes[0].strike, 4_050.0);
    assert_eq!(moved.call_wall, Some(4_100.0));
    assert_eq!(moved.put_wall, Some(3_900.0));
    assert_eq!(moved.gamma_flip, Some(4_020.0));
    assert_eq!(moved.proxy.as_ref().unwrap().target_spot, 4_000.0);
    assert!(Arc::ptr_eq(&first, &moved));
    assert_eq!(first.strikes[0].net_gex_1pct, moved.strikes[0].net_gex_1pct);
    assert!(
        value
            .due_quantwheel_fetches(now.saturating_add(1), true)
            .is_empty()
    );
    assert!(
        !value
            .due_quantwheel_fetches(now.saturating_add(QUANTWHEEL_REFRESH_MS), true)
            .is_empty()
    );
}

#[test]
fn gld_and_ndx_quantwheel_state_are_independent() {
    let now = UnixMs::new(1_800_000_000_000);
    let mut value = coordinator();
    value.set_consumers([GexSource::xaut_gld(), GexSource::nq_ndx()]);
    let due = value.due_quantwheel_fetches(now, true);
    assert_eq!(due.len(), 2);

    let mut ndx = quantwheel_source_at(now, 20_000.0);
    ndx.underlying = OptionsUnderlying::Ndx;
    value.complete_quantwheel(OptionsUnderlying::Ndx, Ok(ndx), now);
    assert!(
        value
            .mapped_quantwheel(
                OptionsUnderlying::Ndx,
                GexExpiryFilter::SevenDays,
                nq_ticker(),
                21_000.0
            )
            .is_some()
    );
    assert!(
        value
            .mapped_quantwheel(
                OptionsUnderlying::Gld,
                GexExpiryFilter::SevenDays,
                xaut_ticker(),
                4_000.0
            )
            .is_none()
    );
}

#[test]
fn new_quantwheel_snapshot_creates_a_new_mapping_anchor() {
    let t1 = UnixMs::new(1_800_000_000_000);
    let t2 = t1.saturating_add(QUANTWHEEL_REFRESH_MS);
    let mut value = coordinator();
    value.set_consumers([GexSource::xaut_gld()]);
    value.complete_quantwheel(
        OptionsUnderlying::Gld,
        Ok(quantwheel_source_at(t1, 400.0)),
        t1,
    );
    let first = value
        .mapped_quantwheel(
            OptionsUnderlying::Gld,
            GexExpiryFilter::SevenDays,
            xaut_ticker(),
            4_000.0,
        )
        .expect("first mapping");

    value.complete_quantwheel(
        OptionsUnderlying::Gld,
        Ok(quantwheel_source_at(t2, 401.0)),
        t2,
    );
    let second = value
        .mapped_quantwheel(
            OptionsUnderlying::Gld,
            GexExpiryFilter::SevenDays,
            xaut_ticker(),
            4_100.0,
        )
        .expect("second mapping");

    assert_eq!(first.strikes[0].strike, 4_050.0);
    assert!((second.strikes[0].strike - (405.0 * 4_100.0 / 401.0)).abs() < 1e-9);
    assert_eq!(second.proxy.as_ref().unwrap().source_spot, 401.0);
    assert_eq!(second.proxy.as_ref().unwrap().target_spot, 4_100.0);
}

#[test]
fn historical_proxy_snapshots_keep_their_original_mapping() {
    let t1 = UnixMs::new(1_800_000_000_000);
    let t2 = t1.saturating_add(QUANTWHEEL_REFRESH_MS);
    let mut value = coordinator();
    value.set_consumers([GexSource::xaut_gld()]);
    value.complete_quantwheel(
        OptionsUnderlying::Gld,
        Ok(quantwheel_source_at(t1, 400.0)),
        t1,
    );
    value
        .mapped_quantwheel(
            OptionsUnderlying::Gld,
            GexExpiryFilter::SevenDays,
            xaut_ticker(),
            4_000.0,
        )
        .expect("first mapping");
    value
        .mapped_quantwheel(
            OptionsUnderlying::Gld,
            GexExpiryFilter::SevenDays,
            xaut_ticker(),
            4_100.0,
        )
        .expect("same mapping after realtime move");

    value.complete_quantwheel(
        OptionsUnderlying::Gld,
        Ok(quantwheel_source_at(t2, 401.0)),
        t2,
    );
    value
        .mapped_quantwheel(
            OptionsUnderlying::Gld,
            GexExpiryFilter::SevenDays,
            xaut_ticker(),
            4_100.0,
        )
        .expect("second mapping");
    let history = value.mapped_quantwheel_history(
        OptionsUnderlying::Gld,
        GexExpiryFilter::SevenDays,
        xaut_ticker(),
        24 * 60,
        t2,
    );

    assert_eq!(history.len(), 2);
    assert_eq!(history[0].strikes[0].strike, 4_050.0);
    assert_eq!(history[0].proxy.as_ref().unwrap().target_spot, 4_000.0);
    assert!((history[1].strikes[0].strike - (405.0 * 4_100.0 / 401.0)).abs() < 1e-9);
}

#[test]
fn quantwheel_target_mapping_is_ticker_specific_and_consumer_order_independent() {
    fn map_in_order(targets: [(Ticker, f64); 2]) -> (f64, f64) {
        let now = UnixMs::new(1_800_000_000_000);
        let mut value = coordinator();
        value.set_consumers([GexSource::nq_ndx()]);
        value.complete_quantwheel(
            OptionsUnderlying::Ndx,
            Ok(ndx_source_at(now, 30_000.0)),
            now,
        );
        for (ticker, anchor) in targets {
            value
                .mapped_quantwheel(
                    OptionsUnderlying::Ndx,
                    GexExpiryFilter::SevenDays,
                    ticker,
                    anchor,
                )
                .expect("target mapping");
        }
        let nas100 = value.mapped_quantwheel_history(
            OptionsUnderlying::Ndx,
            GexExpiryFilter::SevenDays,
            nas100_ticker(),
            24 * 60,
            now,
        )[0]
        .strikes[0]
            .strike;
        let nq = value.mapped_quantwheel_history(
            OptionsUnderlying::Ndx,
            GexExpiryFilter::SevenDays,
            nq_ticker(),
            24 * 60,
            now,
        )[0]
        .strikes[0]
            .strike;
        (nas100, nq)
    }

    let nas_first = map_in_order([(nas100_ticker(), 29_700.0), (nq_ticker(), 30_150.0)]);
    let nq_first = map_in_order([(nq_ticker(), 30_150.0), (nas100_ticker(), 29_700.0)]);
    assert_eq!(nas_first, nq_first);
    assert_ne!(nas_first.0, nas_first.1);
    assert!((nas_first.0 - 400.95).abs() < 1.0e-9);
    assert!((nas_first.1 - 407.025).abs() < 1.0e-9);
}

#[test]
fn quantwheel_expiry_histories_are_isolated() {
    let t1 = UnixMs::new(1_800_000_000_000);
    let t2 = t1.saturating_add(QUANTWHEEL_REFRESH_MS);
    let mut value = coordinator();
    value.set_consumers([(GexSource::nq_ndx(), GexExpiryFilter::SevenDays)]);
    value.complete_quantwheel(OptionsUnderlying::Ndx, Ok(ndx_source_at(t1, 30_000.0)), t1);
    value
        .mapped_quantwheel(
            OptionsUnderlying::Ndx,
            GexExpiryFilter::SevenDays,
            nas100_ticker(),
            29_700.0,
        )
        .unwrap();

    value.set_consumers([(GexSource::nq_ndx(), GexExpiryFilter::ThirtyDays)]);
    value.complete_quantwheel(OptionsUnderlying::Ndx, Ok(ndx_source_at(t2, 30_100.0)), t2);
    value
        .mapped_quantwheel(
            OptionsUnderlying::Ndx,
            GexExpiryFilter::ThirtyDays,
            nas100_ticker(),
            29_800.0,
        )
        .unwrap();

    let seven = value.mapped_quantwheel_history(
        OptionsUnderlying::Ndx,
        GexExpiryFilter::SevenDays,
        nas100_ticker(),
        24 * 60,
        t2,
    );
    let thirty = value.mapped_quantwheel_history(
        OptionsUnderlying::Ndx,
        GexExpiryFilter::ThirtyDays,
        nas100_ticker(),
        24 * 60,
        t2,
    );
    assert_eq!(seven.len(), 1);
    assert_eq!(thirty.len(), 1);
    assert_eq!(seven[0].expiry_filter, GexExpiryFilter::SevenDays);
    assert_eq!(thirty[0].expiry_filter, GexExpiryFilter::ThirtyDays);
}

#[test]
fn identical_quantwheel_payloads_at_distinct_times_remain_observations() {
    let t1 = UnixMs::new(1_800_000_000_000);
    let mut value = coordinator();
    value.set_consumers([GexSource::nq_ndx()]);
    for offset in [0, QUANTWHEEL_REFRESH_MS, 2 * QUANTWHEEL_REFRESH_MS] {
        let observed_at = t1.saturating_add(offset);
        value.complete_quantwheel(
            OptionsUnderlying::Ndx,
            Ok(ndx_source_at(observed_at, 30_000.0)),
            observed_at,
        );
    }
    value
        .mapped_quantwheel(
            OptionsUnderlying::Ndx,
            GexExpiryFilter::SevenDays,
            nas100_ticker(),
            29_700.0,
        )
        .unwrap();
    let history = value.mapped_quantwheel_history(
        OptionsUnderlying::Ndx,
        GexExpiryFilter::SevenDays,
        nas100_ticker(),
        24 * 60,
        t1.saturating_add(2 * QUANTWHEEL_REFRESH_MS),
    );
    assert_eq!(history.len(), 3);
    assert_eq!(history[0].observed_at, t1);
    assert_eq!(
        history[2].observed_at,
        t1.saturating_add(2 * QUANTWHEEL_REFRESH_MS)
    );
}

#[test]
fn quantwheel_failure_keeps_last_valid_snapshot() {
    let now = UnixMs::new(1_800_000_000_000);
    let mut value = coordinator();
    value.set_consumers([GexSource::xaut_gld()]);
    assert!(!value.due_quantwheel_fetches(now, true).is_empty());
    value.complete_quantwheel(OptionsUnderlying::Gld, Ok(quantwheel_source(now)), now);
    assert!(
        !value
            .due_quantwheel_fetches(now.saturating_add(QUANTWHEEL_REFRESH_MS), true)
            .is_empty()
    );
    value.complete_quantwheel(
        OptionsUnderlying::Gld,
        Err("remote unavailable".into()),
        now.saturating_add(QUANTWHEEL_REFRESH_MS),
    );
    assert!(
        value
            .mapped_quantwheel(
                OptionsUnderlying::Gld,
                GexExpiryFilter::SevenDays,
                xaut_ticker(),
                4_000.0
            )
            .is_some()
    );
    assert_eq!(
        value.quantwheel_freshness(
            OptionsUnderlying::Gld,
            now.saturating_add(QUANTWHEEL_REFRESH_MS)
        ),
        GexFreshness::Error
    );
}

#[test]
fn anonymous_quota_blocks_retries_until_the_daily_reset() {
    let now = UnixMs::new(1_800_000_000_000);
    let reset_at = now.saturating_add(6 * 60 * 60 * 1_000);
    let mut value = coordinator();
    value.set_consumers([GexSource::xaut_gld()]);
    assert!(!value.due_quantwheel_fetches(now, true).is_empty());
    value.complete_quantwheel_fetch(
        QuantWheelFetchCompletion {
            underlying: OptionsUnderlying::Gld,
            expiry_filter: GexExpiryFilter::SevenDays,
            epoch: value.persistence_epoch(),
            expiration_count: 0,
            resolved_expirations: Arc::from([]),
            result: Err("daily limit reached".into()),
            quota: Some(QuantWheelQuota {
                limit: 5,
                limit_is_estimate: false,
                remaining: Some(0),
                reset_at,
                reset_is_estimate: true,
                authenticated: false,
            }),
            rate_limited: true,
        },
        now,
    );

    assert_eq!(value.quantwheel_quota().unwrap().used(), Some(5));
    assert!(
        value
            .due_quantwheel_fetches(now.saturating_add(5 * 60 * 60 * 1_000), true)
            .is_empty()
    );
    assert!(!value.due_quantwheel_fetches(reset_at, true).is_empty());
}

#[test]
fn failures_backoff_and_keep_last_valid_snapshot() {
    let now = UnixMs::new(1_800_000_000_000);
    let key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
    let mut value = coordinator();
    value.set_consumers([OptionsUnderlying::Btc]);
    seed_instruments(&mut value, now);
    value.complete(
        GexFetchResult::Snapshot {
            key,
            epoch: value.persistence_epoch(),
            result: Ok(snapshot(now)),
        },
        now,
    );
    assert!(
        value
            .derived(OptionsUnderlying::Btc, &Config::default(), now)
            .is_some()
    );
    value.complete(
        GexFetchResult::Snapshot {
            key,
            epoch: value.persistence_epoch(),
            result: Err("network".into()),
        },
        now.saturating_add(MARKET_SNAPSHOT_TTL_MS),
    );
    assert!(
        value
            .derived(OptionsUnderlying::Btc, &Config::default(), now)
            .is_some()
    );
    assert!(
        value
            .due_fetches(now.saturating_add(MARKET_SNAPSHOT_TTL_MS + 1), true)
            .is_empty()
    );
}

#[test]
fn config_only_changes_derived_cache_and_raw_revision_invalidates_it() {
    let now = UnixMs::new(1_800_000_000_000);
    let key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
    let mut value = coordinator();
    value.set_consumers([OptionsUnderlying::Btc]);
    seed_instruments(&mut value, now);
    value.complete(
        GexFetchResult::Snapshot {
            key,
            epoch: value.persistence_epoch(),
            result: Ok(snapshot(now)),
        },
        now,
    );
    let first = value
        .derived(OptionsUnderlying::Btc, &Config::default(), now)
        .expect("derived");
    let absolute = value
        .derived(
            OptionsUnderlying::Btc,
            &Config {
                sign_model: GexSignModel::AbsoluteGamma,
                ..Config::default()
            },
            now,
        )
        .expect("derived");
    assert_ne!(first.model, absolute.model);
    assert!(value.due_fetches(now, true).is_empty());
    value.complete(
        GexFetchResult::Snapshot {
            key,
            epoch: value.persistence_epoch(),
            result: Ok(snapshot(now.saturating_add(1))),
        },
        now.saturating_add(1),
    );
    let second = value
        .derived(OptionsUnderlying::Btc, &Config::default(), now)
        .expect("derived");
    assert!(!Arc::ptr_eq(&first, &second));
}

#[test]
fn reconnect_forces_refresh_and_freshness_transitions() {
    let now = UnixMs::new(1_800_000_000_000);
    let key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
    let mut value = coordinator();
    value.set_consumers([OptionsUnderlying::Btc]);
    seed_instruments(&mut value, now);
    value.complete(
        GexFetchResult::Snapshot {
            key,
            epoch: value.persistence_epoch(),
            result: Ok(snapshot(now)),
        },
        now,
    );
    assert_eq!(
        value.freshness(OptionsUnderlying::Btc, now),
        GexFreshness::Fresh
    );
    assert_eq!(
        value.freshness(
            OptionsUnderlying::Btc,
            now.saturating_add(FRESH_THRESHOLD_MS + 1)
        ),
        GexFreshness::Stale
    );
    assert_eq!(
        value.freshness(
            OptionsUnderlying::Btc,
            now.saturating_add(EXPIRED_THRESHOLD_MS + 1)
        ),
        GexFreshness::Expired
    );
    value.reconnect();
    assert_eq!(value.due_fetches(now.saturating_add(1), true).len(), 1);
}

#[test]
fn corrupt_persistent_snapshot_is_ignored() {
    let path = std::env::temp_dir().join(format!(
        "flowsurface-gex-corrupt-{}.json",
        uuid::Uuid::new_v4()
    ));
    std::fs::write(&path, b"not-json").expect("fixture");
    let value = GexDataCoordinator::new(path.clone());
    assert!(value.raw_snapshots().is_empty());
    let _ = std::fs::remove_file(path);
}

#[test]
fn persistent_snapshot_loads_stale_and_refreshes_with_consumer() {
    let path = std::env::temp_dir().join(format!(
        "flowsurface-gex-persisted-{}.json",
        uuid::Uuid::new_v4()
    ));
    let now = UnixMs::new(1_800_000_000_000);
    let key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
    let _writer_guard = writer_test_guard();
    let mut first = GexDataCoordinator::new(path.clone());
    first.complete(
        GexFetchResult::Snapshot {
            key,
            epoch: first.persistence_epoch(),
            result: Ok(snapshot(now)),
        },
        now,
    );
    let due = now.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS);
    let save = first.take_persistent_save(due).expect("due save");
    save.write_inner().expect("persist snapshot");
    first.complete_persistent_save(save.epoch(), save.revision(), Ok(()), due);
    let mut restored = GexDataCoordinator::new(path.clone());
    assert_eq!(
        restored.freshness(OptionsUnderlying::Btc, now),
        GexFreshness::Stale
    );
    restored.set_consumers([OptionsUnderlying::Btc]);
    assert!(matches!(
        restored.due_fetches(now, true).as_slice(),
        [GexFetchKind::Instruments(_)]
    ));
    let _ = std::fs::remove_file(path);
}

#[test]
fn persistent_save_is_debounced_coalesced_and_atomic() {
    let _writer_guard = writer_test_guard();
    let path = std::env::temp_dir().join(format!(
        "flowsurface-gex-debounced-{}.json",
        uuid::Uuid::new_v4()
    ));
    let now = UnixMs::new(1_800_000_000_000);
    let key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
    let mut value = GexDataCoordinator::new(path.clone());
    value.complete(
        GexFetchResult::Snapshot {
            key,
            epoch: value.persistence_epoch(),
            result: Ok(snapshot(now)),
        },
        now,
    );
    assert!(!path.exists());
    assert!(
        value
            .take_persistent_save(now.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS - 1))
            .is_none()
    );

    let second = now.saturating_add(400);
    value.complete(
        GexFetchResult::Snapshot {
            key,
            epoch: value.persistence_epoch(),
            result: Ok(snapshot(second)),
        },
        second,
    );
    assert!(
        value
            .take_persistent_save(now.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS))
            .is_none()
    );
    let due = second.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS);
    let save = value.take_persistent_save(due).expect("coalesced save");
    assert!(value.take_persistent_save(due).is_none());
    save.write_inner().expect("atomic persistence");
    assert!(!path.with_extension("tmp").exists());
    let bytes = std::fs::read(&path).expect("saved snapshot");
    let json: serde_json::Value = serde_json::from_slice(&bytes).expect("valid json");
    assert_eq!(json["schema"], 1);
    assert_eq!(json["snapshots"].as_array().expect("snapshots").len(), 1);
    value.complete_persistent_save(save.epoch(), save.revision(), Ok(()), due);
    assert!(
        value
            .take_persistent_save(due.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS))
            .is_none()
    );

    let mut restored = GexDataCoordinator::new(path.clone());
    assert_eq!(
        restored.freshness(OptionsUnderlying::Btc, second),
        GexFreshness::Stale
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn stale_save_cannot_overwrite_newer_snapshot() {
    let path = std::env::temp_dir().join(format!(
        "flowsurface-gex-stale-revision-{}.json",
        uuid::Uuid::new_v4()
    ));
    let older_time = UnixMs::new(1_800_000_000_000);
    let newer_time = UnixMs::new(1_800_000_000_500);
    let _writer_guard = writer_test_guard();
    let newer = PendingGexSave::new(1, 0, 2, path.clone(), vec![Arc::new(snapshot(newer_time))]);
    newer.write_inner().expect("write newer snapshot");

    let stale = PendingGexSave::new(1, 0, 1, path.clone(), vec![Arc::new(snapshot(older_time))]);
    stale.write_inner().expect("skip stale save");

    let loaded = load_persistent_snapshots(&path);
    assert_eq!(loaded.len(), 1);
    assert_eq!(
        loaded[0].observed_at, newer_time,
        "newer snapshot must remain on disk after a late older save"
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn invalidation_cancels_pending_save_and_blocks_stale_resurrection() {
    let _writer_guard = writer_test_guard();
    let path = std::env::temp_dir().join(format!(
        "flowsurface-gex-invalidation-race-{}.json",
        uuid::Uuid::new_v4()
    ));
    let now = UnixMs::new(1_800_000_000_000);
    let key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
    let mut value = GexDataCoordinator::new(path.clone());
    value.complete(
        GexFetchResult::Snapshot {
            key,
            epoch: value.persistence_epoch(),
            result: Ok(snapshot(now)),
        },
        now,
    );
    let due = now.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS);
    let stale_save = value.take_persistent_save(due).expect("in-flight save");
    stale_save.write_inner().expect("initial save");
    assert!(path.exists());

    value.invalidate_persistent().expect("invalidate cache");
    assert!(!path.exists());
    assert!(
        value
            .take_persistent_save(due.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS))
            .is_none(),
        "invalidate must cancel pending debounced saves"
    );

    stale_save
        .write_inner()
        .expect("stale in-flight write skipped");
    assert!(
        !path.exists(),
        "stale in-flight save must not resurrect the invalidated cache"
    );
    value.complete_persistent_save(stale_save.epoch(), stale_save.revision(), Ok(()), due);
    assert!(!path.exists());

    let stale_epoch = PendingGexSave::new(
        value.persistence_owner_id(),
        0,
        99,
        path.clone(),
        vec![Arc::new(snapshot(now))],
    );
    stale_epoch
        .write_inner()
        .expect("stale epoch write skipped");
    assert!(
        !path.exists(),
        "save from superseded epoch must not recreate the cache"
    );
}

#[test]
fn shutdown_flush_persists_dirty_snapshot_synchronously() {
    let _writer_guard = writer_test_guard();
    let path = std::env::temp_dir().join(format!(
        "flowsurface-gex-shutdown-flush-{}.json",
        uuid::Uuid::new_v4()
    ));
    let now = UnixMs::new(1_800_000_000_000);
    let key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
    let mut value = GexDataCoordinator::new(path.clone());
    value.complete(
        GexFetchResult::Snapshot {
            key,
            epoch: value.persistence_epoch(),
            result: Ok(snapshot(now)),
        },
        now,
    );
    assert!(!path.exists(), "debounced save is not due yet");

    value
        .flush_pending_save()
        .expect("shutdown flush writes dirty snapshot");
    let loaded = load_persistent_snapshots(&path);
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].observed_at, now);
    assert!(
        value
            .take_persistent_save(now.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS))
            .is_none(),
        "flush must clear dirty state"
    );
    let _ = std::fs::remove_file(path);
}

fn proxy_point(observed_at: i64, total_gex: f64) -> GexProxyHistoryPoint {
    GexProxyHistoryPoint {
        observed_at,
        source_spot: 100_000.0,
        total_gex,
        flip_level: Some(100_000.0),
        call_wall: Some(102_000.0),
        put_wall: Some(98_000.0),
        positive_level_1: Some(101_000.0),
        positive_level_2: None,
        negative_level_1: Some(99_000.0),
        negative_level_2: None,
    }
}

#[test]
fn proxy_scheduler_is_independent_offline_bounded_and_reconnectable() {
    let now = UnixMs::new(1_800_000_000_000);
    let mut value = coordinator();
    assert!(value.due_proxy_fetches(now, true).is_empty());
    value.set_consumers([OptionsUnderlying::Btc]);
    assert!(value.due_proxy_fetches(now, false).is_empty());
    assert_eq!(value.due_proxy_fetches(now, true), [OptionsUnderlying::Btc]);
    assert!(value.due_proxy_fetches(now, true).is_empty());
    value.complete_proxy(
        proxy_completion(
            value.persistence_epoch(),
            OptionsUnderlying::Btc,
            Ok(GexProxyHistoryResponse {
                points: vec![proxy_point(now.as_u64() as i64, 1.0)],
                stale: false,
            }),
        ),
        now,
    );
    assert!(
        value
            .due_proxy_fetches(now.saturating_add(PROXY_REFRESH_MS - 1), true)
            .is_empty()
    );
    assert_eq!(
        value.due_proxy_fetches(now.saturating_add(PROXY_REFRESH_MS), true),
        [OptionsUnderlying::Btc]
    );
    value.complete_proxy(
        proxy_completion(
            value.persistence_epoch(),
            OptionsUnderlying::Btc,
            Ok(GexProxyHistoryResponse {
                points: vec![proxy_point(now.as_u64() as i64, 1.0)],
                stale: false,
            }),
        ),
        now.saturating_add(PROXY_REFRESH_MS),
    );
    value.reconnect();
    assert_eq!(
        value.due_proxy_fetches(now.saturating_add(PROXY_REFRESH_MS + 1), true),
        [OptionsUnderlying::Btc]
    );
}

#[test]
fn proxy_error_does_not_change_deribit_freshness_or_error() {
    let now = UnixMs::new(1_800_000_000_000);
    let key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
    let mut value = coordinator();
    value.set_consumers([OptionsUnderlying::Btc]);
    value.complete(
        GexFetchResult::Snapshot {
            key,
            epoch: value.persistence_epoch(),
            result: Ok(snapshot(now)),
        },
        now,
    );
    let _ = value.due_proxy_fetches(now, true);
    value.complete_proxy(
        proxy_completion(
            value.persistence_epoch(),
            OptionsUnderlying::Btc,
            Err("remote unavailable".into()),
        ),
        now,
    );
    assert_eq!(
        value.freshness(OptionsUnderlying::Btc, now),
        GexFreshness::Fresh
    );
    assert!(value.last_error(OptionsUnderlying::Btc).is_none());
    assert_eq!(
        value.proxy_freshness(OptionsUnderlying::Btc, now),
        GexFreshness::Error
    );
}

#[test]
fn stale_proxy_response_never_replaces_valid_cache() {
    let now = UnixMs::new(1_800_000_000_000);
    let mut value = coordinator();
    value.complete_proxy(
        proxy_completion(
            value.persistence_epoch(),
            OptionsUnderlying::Btc,
            Ok(GexProxyHistoryResponse {
                points: vec![proxy_point(now.as_u64() as i64, 10.0)],
                stale: false,
            }),
        ),
        now,
    );
    value.complete_proxy(
        proxy_completion(
            value.persistence_epoch(),
            OptionsUnderlying::Btc,
            Ok(GexProxyHistoryResponse {
                points: vec![proxy_point(now.as_u64() as i64 + 1, 999.0)],
                stale: true,
            }),
        ),
        now.saturating_add(1),
    );
    let history = value.proxy_history(OptionsUnderlying::Btc, now.saturating_add(1));
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].total_gex, 10.0);
    assert_eq!(
        value.proxy_freshness(OptionsUnderlying::Btc, now),
        GexFreshness::Stale
    );
}

fn heatmap_snapshot(observed_at: UnixMs, model: GexSignModel) -> Arc<GexSnapshot> {
    Arc::new(calculate_gex_at(
        &snapshot(observed_at),
        &Config {
            sign_model: model,
            ..Config::default()
        },
        observed_at,
    ))
}

#[test]
fn history_is_ordered_deduplicated_and_pruned() {
    let now = UnixMs::new(1_800_100_000_000);
    let mut value = coordinator();
    let key = DerivedGexSeriesKey {
        chain: OptionsChainKey::deribit(OptionsUnderlying::Btc),
        model: GexSignModel::CallPutOiProxy,
        gamma_source: GexGammaSource::ProviderNativePreferred,
        expiry: GexExpiryFilter::SevenDays,
        scenario_resolution: GexScenarioResolution::Samples512,
        min_oi_bits: 0.0f64.to_bits(),
        min_gex_bits: 0.0f64.to_bits(),
    };
    let newer = now.saturating_sub(1_000);
    let older = now.saturating_sub(2_000);
    value.append_history(key, 2, heatmap_snapshot(newer, key.model), now);
    value.append_history(key, 1, heatmap_snapshot(older, key.model), now);
    value.append_history(key, 3, heatmap_snapshot(newer, key.model), now);
    assert_eq!(value.derived_history()[&key].len(), 2);
    assert_eq!(value.derived_history()[&key][0].value.observed_at, older);
    let expired = now.saturating_sub(24 * 60 * 60 * 1_000 + 1);
    value.append_history(key, 4, heatmap_snapshot(expired, key.model), now);
    assert!(
        value.derived_history()[&key]
            .iter()
            .all(|entry| entry.value.observed_at != expired)
    );
}

#[test]
fn histories_are_separated_by_dataset_configuration() {
    let now = UnixMs::new(1_800_100_000_000);
    let mut value = coordinator();
    let base = DerivedGexSeriesKey {
        chain: OptionsChainKey::deribit(OptionsUnderlying::Btc),
        model: GexSignModel::CallPutOiProxy,
        gamma_source: GexGammaSource::ProviderNativePreferred,
        expiry: GexExpiryFilter::SevenDays,
        scenario_resolution: GexScenarioResolution::Samples512,
        min_oi_bits: 0.0f64.to_bits(),
        min_gex_bits: 0.0f64.to_bits(),
    };
    let absolute = DerivedGexSeriesKey {
        model: GexSignModel::AbsoluteGamma,
        ..base
    };
    value.append_history(base, 1, heatmap_snapshot(now, base.model), now);
    value.append_history(absolute, 1, heatmap_snapshot(now, absolute.model), now);
    assert_eq!(value.derived_history().len(), 2);
    assert!(!Arc::ptr_eq(
        &value.derived_history()[&base][0].value,
        &value.derived_history()[&absolute][0].value
    ));
}

#[test]
fn history_has_an_absolute_snapshot_cap() {
    let now = UnixMs::new(1_800_100_000_000);
    let mut value = coordinator();
    let key = DerivedGexSeriesKey {
        chain: OptionsChainKey::deribit(OptionsUnderlying::Btc),
        model: GexSignModel::CallPutOiProxy,
        gamma_source: GexGammaSource::ProviderNativePreferred,
        expiry: GexExpiryFilter::SevenDays,
        scenario_resolution: GexScenarioResolution::Samples512,
        min_oi_bits: 0.0f64.to_bits(),
        min_gex_bits: 0.0f64.to_bits(),
    };
    let template = heatmap_snapshot(now, key.model);
    for revision in 0..5_761u64 {
        let mut snapshot = (*template).clone();
        snapshot.observed_at = now.saturating_sub(5_761 - revision);
        value.append_history(key, revision + 1, Arc::new(snapshot), now);
    }
    assert_eq!(value.derived_history()[&key].len(), 5_760);
}

#[test]
fn derive_scheduling_is_offline_safe_overlapping_and_reconnect_forced() {
    let now = UnixMs::new(1_800_000_000_000);
    let mut value = coordinator();
    value.set_consumers([OptionsUnderlying::Btc]);
    assert!(value.due_derive_instrument_fetches(now, false).is_empty());
    assert!(value.due_derive_trade_fetches(now, false).is_empty());
    assert_eq!(
        value.due_derive_instrument_fetches(now, true),
        [OptionsUnderlying::Btc]
    );
    let contract = instrument();
    value.complete_derive_instruments(
        DeriveInstrumentsFetchResult {
            underlying: OptionsUnderlying::Btc,
            epoch: value.persistence_epoch(),
            result: Ok(vec![DeriveOptionInstrument {
                instrument_name: contract.instrument_name,
                key: exchange::options::OptionContractMatchKey::new(
                    contract.underlying,
                    contract.expiration_timestamp,
                    contract.strike,
                    contract.right,
                )
                .expect("key"),
                expiration_timestamp: contract.expiration_timestamp,
            }]),
        },
        now,
    );
    let request = value
        .due_derive_trade_fetches(now, true)
        .into_iter()
        .next()
        .expect("initial backfill");
    assert_eq!(request.from, now.saturating_sub(DERIVE_INITIAL_BACKFILL_MS));
    value.complete_derive_trades(
        DeriveTradesFetchResult {
            underlying: OptionsUnderlying::Btc,
            epoch: value.persistence_epoch(),
            result: Ok(Vec::new()),
        },
        now,
    );
    assert!(
        value
            .due_derive_trade_fetches(now.saturating_add(DERIVE_TRADE_REFRESH_MS - 1), true)
            .is_empty()
    );
    value.reconnect();
    assert_eq!(
        value
            .due_derive_instrument_fetches(now.saturating_add(1), true)
            .len(),
        1
    );
    assert_eq!(
        value
            .due_derive_trade_fetches(now.saturating_add(1), true)
            .len(),
        1
    );
}

#[test]
fn derive_backoff_and_errors_are_independent_from_deribit() {
    let now = UnixMs::new(1_800_000_000_000);
    let key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
    let mut value = coordinator();
    value.set_consumers([OptionsUnderlying::Btc]);
    value.complete(
        GexFetchResult::Snapshot {
            key,
            epoch: value.persistence_epoch(),
            result: Ok(snapshot(now)),
        },
        now,
    );
    let _ = value.due_derive_instrument_fetches(now, true);
    value.complete_derive_instruments(
        DeriveInstrumentsFetchResult {
            underlying: OptionsUnderlying::Btc,
            epoch: value.persistence_epoch(),
            result: Err("derive unavailable".into()),
        },
        now,
    );
    assert!(
        value
            .due_derive_instrument_fetches(now.saturating_add(1), true)
            .is_empty()
    );
    assert_eq!(
        value.freshness(OptionsUnderlying::Btc, now),
        GexFreshness::Fresh
    );
    assert!(value.last_error(OptionsUnderlying::Btc).is_none());
    assert_eq!(
        value.derive_freshness(OptionsUnderlying::Btc, now),
        GexFreshness::Error
    );
}

#[test]
fn async_cache_loads_are_epoch_gated_across_persistent_invalidation() {
    let _epoch_guard = crate::connector::persistent_cache::CACHE_EPOCH_TEST_LOCK
        .lock()
        .unwrap();
    let _writer_guard = writer_test_guard();
    let now = UnixMs::new(1_800_200_000_000);
    let mut value = coordinator();
    value.enable_persistent_cache_for_test();
    let key = DerivedGexSeriesKey {
        chain: OptionsChainKey::deribit(OptionsUnderlying::Btc),
        model: GexSignModel::CallPutOiProxy,
        gamma_source: GexGammaSource::ProviderNativePreferred,
        expiry: GexExpiryFilter::SevenDays,
        scenario_resolution: GexScenarioResolution::Samples512,
        min_oi_bits: 0.0f64.to_bits(),
        min_gex_bits: 0.0f64.to_bits(),
    };
    let config = Config {
        sign_model: key.model,
        expiry_filter: key.expiry,
        gamma_source: key.gamma_source,
        scenario_resolution: key.scenario_resolution,
        ..Config::default()
    };

    let _ = value.history(OptionsUnderlying::Btc, &config, 60, now);
    let _ = value.proxy_history(OptionsUnderlying::Btc, now);
    let requests = value.take_cache_load_requests(now);
    let (old_history_epoch, old_history_cache_epoch) = requests
        .iter()
        .find_map(|request| match request {
            GexCacheLoadRequest::GexHistory {
                key: request_key,
                epoch,
                cache_epoch,
                ..
            } if *request_key == key => Some((*epoch, *cache_epoch)),
            _ => None,
        })
        .expect("history cache load request");
    let (old_proxy_epoch, old_proxy_cache_epoch) = requests
        .iter()
        .find_map(|request| match request {
            GexCacheLoadRequest::ProxyHistory {
                underlying,
                epoch,
                cache_epoch,
            } if *underlying == OptionsUnderlying::Btc => Some((*epoch, *cache_epoch)),
            _ => None,
        })
        .expect("proxy cache load request");

    let pre_invalidation_snapshot =
        (*heatmap_snapshot(now.saturating_sub(10_000), key.model)).clone();
    let stale_history_result = GexCacheLoadResult::GexHistory {
        key,
        epoch: old_history_epoch,
        cache_epoch: old_history_cache_epoch,
        result: Ok((
            GexHistoryCacheRead {
                snapshots: vec![pre_invalidation_snapshot.clone()],
                ..GexHistoryCacheRead::default()
            },
            GexHistoryCacheRead::default(),
        )),
    };
    let stale_proxy_result = GexCacheLoadResult::ProxyHistory {
        underlying: OptionsUnderlying::Btc,
        epoch: old_proxy_epoch,
        cache_epoch: old_proxy_cache_epoch,
        result: Ok(CacheRecord::Found(vec![proxy_point(
            now.as_u64() as i64,
            10.0,
        )])),
    };

    value.invalidate_persistent().unwrap();
    assert!(
        value.take_cache_load_requests(now).is_empty(),
        "invalidation must drop pending pre-invalidation cache loads"
    );
    value.complete_cache_load(stale_history_result, now);
    value.complete_cache_load(stale_proxy_result, now);
    assert!(
        value.derived_history().is_empty(),
        "pre-invalidation history read must not repopulate state"
    );
    assert!(
        value.proxy_history(OptionsUnderlying::Btc, now).is_empty(),
        "pre-invalidation proxy read must not repopulate state"
    );

    let _ = value.history(OptionsUnderlying::Btc, &config, 60, now);
    let fresh_requests = value.take_cache_load_requests(now);
    let (fresh_history_epoch, fresh_history_cache_epoch) = fresh_requests
        .iter()
        .find_map(|request| match request {
            GexCacheLoadRequest::GexHistory {
                key: request_key,
                epoch,
                cache_epoch,
                ..
            } if *request_key == key => Some((*epoch, *cache_epoch)),
            _ => None,
        })
        .expect("fresh history cache load request");
    let (fresh_proxy_epoch, fresh_proxy_cache_epoch) = fresh_requests
        .iter()
        .find_map(|request| match request {
            GexCacheLoadRequest::ProxyHistory {
                underlying,
                epoch,
                cache_epoch,
            } if *underlying == OptionsUnderlying::Btc => Some((*epoch, *cache_epoch)),
            _ => None,
        })
        .expect("fresh proxy cache load request");
    assert!(fresh_history_epoch > old_history_epoch);
    assert!(fresh_proxy_epoch > old_proxy_epoch);

    value.complete_cache_load(
        GexCacheLoadResult::GexHistory {
            key,
            epoch: fresh_history_epoch,
            cache_epoch: fresh_history_cache_epoch,
            result: Ok((
                GexHistoryCacheRead {
                    snapshots: vec![pre_invalidation_snapshot],
                    ..GexHistoryCacheRead::default()
                },
                GexHistoryCacheRead::default(),
            )),
        },
        now,
    );
    value.complete_cache_load(
        GexCacheLoadResult::ProxyHistory {
            underlying: OptionsUnderlying::Btc,
            epoch: fresh_proxy_epoch,
            cache_epoch: fresh_proxy_cache_epoch,
            result: Ok(CacheRecord::Found(vec![proxy_point(
                now.as_u64() as i64,
                20.0,
            )])),
        },
        now,
    );
    assert_eq!(
        value.derived_history().get(&key).map(VecDeque::len),
        Some(1)
    );
    let proxy = value.proxy_history(OptionsUnderlying::Btc, now);
    assert_eq!(proxy.len(), 1);
    assert_eq!(proxy[0].total_gex, 20.0);
}

fn cache_history_key(underlying: OptionsUnderlying) -> (DerivedGexSeriesKey, Config) {
    let config = Config::default();
    let key = DerivedGexSeriesKey {
        chain: OptionsChainKey::deribit(underlying),
        model: config.sign_model,
        expiry: config.expiry_filter,
        min_oi_bits: config.min_open_interest.to_bits(),
        min_gex_bits: config.min_absolute_gex.to_bits(),
        gamma_source: config.gamma_source,
        scenario_resolution: config.scenario_resolution,
    };
    (key, config)
}

fn request_epochs(request: &GexCacheLoadRequest) -> (u64, u64) {
    match request {
        GexCacheLoadRequest::ProxyHistory {
            epoch, cache_epoch, ..
        }
        | GexCacheLoadRequest::DeriveTrades {
            epoch, cache_epoch, ..
        }
        | GexCacheLoadRequest::GexHistory {
            epoch, cache_epoch, ..
        } => (*epoch, *cache_epoch),
    }
}

#[test]
fn cache_load_states_distinguish_not_requested_loading_loaded_empty_and_failure() {
    let now = UnixMs::new(1_800_400_000_000);

    // Proxy load states.
    let mut value = coordinator();
    value.enable_persistent_cache_for_test();
    assert_eq!(
        value.proxy_load_state(OptionsUnderlying::Btc),
        CacheLoadState::NotRequested
    );
    let _ = value.proxy_history(OptionsUnderlying::Btc, now);
    let epoch = value.persistence_epoch();
    let cache_epoch = crate::connector::persistent_cache::current_cache_epoch();
    assert_eq!(
        value.proxy_load_state(OptionsUnderlying::Btc),
        CacheLoadState::Loading {
            epoch,
            cache_epoch,
            attempts: 0
        }
    );
    let requests = value.take_cache_load_requests(now);
    assert_eq!(requests.len(), 1);
    assert_eq!(request_epochs(&requests[0]), (epoch, cache_epoch));
    assert!(matches!(
        &requests[0],
        GexCacheLoadRequest::ProxyHistory {
            underlying: OptionsUnderlying::Btc,
            ..
        }
    ));
    let _ = value.proxy_history(OptionsUnderlying::Btc, now);
    assert!(value.take_cache_load_requests(now).is_empty());
    value.complete_cache_load(
        GexCacheLoadResult::ProxyHistory {
            underlying: OptionsUnderlying::Btc,
            epoch,
            cache_epoch,
            result: Ok(CacheRecord::Missing),
        },
        now,
    );
    assert_eq!(
        value.proxy_load_state(OptionsUnderlying::Btc),
        CacheLoadState::LoadedEmpty
    );
    let _ = value.proxy_history(OptionsUnderlying::Btc, now);
    assert!(value.take_cache_load_requests(now).is_empty());

    let _ = value.proxy_history(OptionsUnderlying::Eth, now);
    let requests = value.take_cache_load_requests(now);
    let (eth_epoch, eth_cache_epoch) = request_epochs(&requests[0]);
    assert_eq!(
        value.proxy_load_state(OptionsUnderlying::Eth),
        CacheLoadState::Loading {
            epoch: eth_epoch,
            cache_epoch: eth_cache_epoch,
            attempts: 0
        }
    );
    value.complete_cache_load(
        GexCacheLoadResult::ProxyHistory {
            underlying: OptionsUnderlying::Eth,
            epoch: eth_epoch,
            cache_epoch: eth_cache_epoch,
            result: Ok(CacheRecord::Found(vec![proxy_point(
                now.as_u64() as i64,
                12.0,
            )])),
        },
        now,
    );
    assert_eq!(
        value.proxy_load_state(OptionsUnderlying::Eth),
        CacheLoadState::Loaded
    );
    assert_eq!(value.proxy_history(OptionsUnderlying::Eth, now).len(), 1);
    assert!(value.take_cache_load_requests(now).is_empty());

    let _ = value.proxy_history(OptionsUnderlying::Sol, now);
    let requests = value.take_cache_load_requests(now);
    let (sol_epoch, sol_cache_epoch) = request_epochs(&requests[0]);
    value.complete_cache_load(
        GexCacheLoadResult::ProxyHistory {
            underlying: OptionsUnderlying::Sol,
            epoch: sol_epoch,
            cache_epoch: sol_cache_epoch,
            result: Err(CacheReadError::QueueSaturated),
        },
        now,
    );
    assert_eq!(
        value.proxy_load_state(OptionsUnderlying::Sol),
        CacheLoadState::TemporaryFailure {
            attempts: 1,
            retry_after: now.saturating_add(CACHE_LOAD_RETRY_BASE_MS),
            last_error: CacheReadError::QueueSaturated,
        }
    );

    // Derive load states.
    let mut value = coordinator();
    value.enable_persistent_cache_for_test();
    assert_eq!(
        value.derive_load_state(OptionsUnderlying::Btc),
        CacheLoadState::NotRequested
    );
    value.set_consumers([OptionsUnderlying::Btc]);
    assert!(matches!(
        value.derive_load_state(OptionsUnderlying::Btc),
        CacheLoadState::Loading { attempts: 0, .. }
    ));
    let requests = value.take_cache_load_requests(now);
    assert_eq!(requests.len(), 1);
    assert!(matches!(
        &requests[0],
        GexCacheLoadRequest::DeriveTrades {
            underlying: OptionsUnderlying::Btc,
            ..
        }
    ));
    let (epoch, cache_epoch) = request_epochs(&requests[0]);
    value.complete_cache_load(
        GexCacheLoadResult::DeriveTrades {
            underlying: OptionsUnderlying::Btc,
            epoch,
            cache_epoch,
            result: Ok(CacheRecord::Missing),
        },
        now,
    );
    assert_eq!(
        value.derive_load_state(OptionsUnderlying::Btc),
        CacheLoadState::LoadedEmpty
    );
    let _ = value.due_derive_instrument_fetches(now, true);
    assert!(value.take_cache_load_requests(now).is_empty());

    value.set_consumers([OptionsUnderlying::Btc, OptionsUnderlying::Eth]);
    let requests = value.take_cache_load_requests(now);
    let eth_request = requests
        .iter()
        .find(|request| {
            matches!(
                request,
                GexCacheLoadRequest::DeriveTrades {
                    underlying: OptionsUnderlying::Eth,
                    ..
                }
            )
        })
        .expect("ETH derive request");
    let (eth_epoch, eth_cache_epoch) = request_epochs(eth_request);
    value.complete_cache_load(
        GexCacheLoadResult::DeriveTrades {
            underlying: OptionsUnderlying::Eth,
            epoch: eth_epoch,
            cache_epoch: eth_cache_epoch,
            result: Ok(CacheRecord::Found(vec![stale_derive_trade(now)])),
        },
        now,
    );
    assert_eq!(
        value.derive_load_state(OptionsUnderlying::Eth),
        CacheLoadState::Loaded
    );
    assert_eq!(
        value.derive_freshness(OptionsUnderlying::Eth, now),
        GexFreshness::Stale
    );
    assert!(value.take_cache_load_requests(now).is_empty());

    value.set_consumers([
        OptionsUnderlying::Btc,
        OptionsUnderlying::Eth,
        OptionsUnderlying::Sol,
    ]);
    let requests = value.take_cache_load_requests(now);
    let sol_request = requests
        .iter()
        .find(|request| {
            matches!(
                request,
                GexCacheLoadRequest::DeriveTrades {
                    underlying: OptionsUnderlying::Sol,
                    ..
                }
            )
        })
        .expect("SOL derive request");
    let (sol_epoch, sol_cache_epoch) = request_epochs(sol_request);
    value.complete_cache_load(
        GexCacheLoadResult::DeriveTrades {
            underlying: OptionsUnderlying::Sol,
            epoch: sol_epoch,
            cache_epoch: sol_cache_epoch,
            result: Err(CacheReadError::WorkerUnavailable),
        },
        now,
    );
    assert_eq!(
        value.derive_load_state(OptionsUnderlying::Sol),
        CacheLoadState::TemporaryFailure {
            attempts: 1,
            retry_after: now.saturating_add(CACHE_LOAD_RETRY_BASE_MS),
            last_error: CacheReadError::WorkerUnavailable,
        }
    );

    // History load states.
    let mut value = coordinator();
    value.enable_persistent_cache_for_test();
    let (key_btc, config) = cache_history_key(OptionsUnderlying::Btc);
    assert_eq!(
        value.history_load_state(key_btc),
        CacheLoadState::NotRequested
    );
    let _ = value.history(OptionsUnderlying::Btc, &config, 60, now);
    let epoch = value.persistence_epoch();
    let cache_epoch = crate::connector::persistent_cache::current_cache_epoch();
    assert_eq!(
        value.history_load_state(key_btc),
        CacheLoadState::Loading {
            epoch,
            cache_epoch,
            attempts: 0
        }
    );
    let requests = value.take_cache_load_requests(now);
    assert_eq!(requests.len(), 1);
    match &requests[0] {
        GexCacheLoadRequest::GexHistory {
            key,
            from,
            to,
            epoch: request_epoch,
            cache_epoch: request_cache_epoch,
        } => {
            assert_eq!(*key, key_btc);
            assert_eq!(*from, now.saturating_sub(24 * 60 * 60 * 1_000));
            assert_eq!(*to, now);
            assert_eq!((*request_epoch, *request_cache_epoch), (epoch, cache_epoch));
        }
        other => panic!("unexpected request: {other:?}"),
    }
    let _ = value.history(OptionsUnderlying::Btc, &config, 60, now);
    assert!(value.take_cache_load_requests(now).is_empty());
    value.complete_cache_load(
        GexCacheLoadResult::GexHistory {
            key: key_btc,
            epoch,
            cache_epoch,
            result: Ok((
                GexHistoryCacheRead::default(),
                GexHistoryCacheRead::default(),
            )),
        },
        now,
    );
    assert_eq!(
        value.history_load_state(key_btc),
        CacheLoadState::LoadedEmpty
    );
    let _ = value.history(OptionsUnderlying::Btc, &config, 60, now);
    assert!(value.take_cache_load_requests(now).is_empty());

    let (key_eth, _) = cache_history_key(OptionsUnderlying::Eth);
    let _ = value.history(OptionsUnderlying::Eth, &config, 60, now);
    let requests = value.take_cache_load_requests(now);
    let (eth_epoch, eth_cache_epoch) = request_epochs(&requests[0]);
    value.complete_cache_load(
        GexCacheLoadResult::GexHistory {
            key: key_eth,
            epoch: eth_epoch,
            cache_epoch: eth_cache_epoch,
            result: Ok((
                GexHistoryCacheRead {
                    snapshots: vec![
                        (*heatmap_snapshot(now.saturating_sub(1_000), key_eth.model)).clone(),
                    ],
                    ..GexHistoryCacheRead::default()
                },
                GexHistoryCacheRead::default(),
            )),
        },
        now,
    );
    assert_eq!(value.history_load_state(key_eth), CacheLoadState::Loaded);
    assert_eq!(
        value.derived_history().get(&key_eth).map(VecDeque::len),
        Some(1)
    );
    assert!(value.take_cache_load_requests(now).is_empty());

    let (key_sol, _) = cache_history_key(OptionsUnderlying::Sol);
    let _ = value.history(OptionsUnderlying::Sol, &config, 60, now);
    let requests = value.take_cache_load_requests(now);
    let (sol_epoch, sol_cache_epoch) = request_epochs(&requests[0]);
    value.complete_cache_load(
        GexCacheLoadResult::GexHistory {
            key: key_sol,
            epoch: sol_epoch,
            cache_epoch: sol_cache_epoch,
            result: Err(CacheReadError::QueueSaturated),
        },
        now,
    );
    assert_eq!(
        value.history_load_state(key_sol),
        CacheLoadState::TemporaryFailure {
            attempts: 1,
            retry_after: now.saturating_add(CACHE_LOAD_RETRY_BASE_MS),
            last_error: CacheReadError::QueueSaturated,
        }
    );
}

#[test]
fn failed_cache_loads_back_off_retry_and_stop_at_max_attempts() {
    let now = UnixMs::new(1_800_500_000_000);
    let mut value = coordinator();
    value.enable_persistent_cache_for_test();
    let (key, config) = cache_history_key(OptionsUnderlying::Btc);
    let _ = value.history(OptionsUnderlying::Btc, &config, 60, now);
    let requests = value.take_cache_load_requests(now);
    assert_eq!(requests.len(), 1);
    let (epoch, cache_epoch) = request_epochs(&requests[0]);

    let mut current_now = now;
    for attempt in 1..=CACHE_LOAD_MAX_ATTEMPTS {
        assert!(matches!(
            value.history_load_state(key),
            CacheLoadState::Loading { attempts, .. } if attempts == attempt - 1
        ));
        let error = if attempt % 2 == 0 {
            CacheReadError::WorkerUnavailable
        } else {
            CacheReadError::QueueSaturated
        };
        value.complete_cache_load(
            GexCacheLoadResult::GexHistory {
                key,
                epoch,
                cache_epoch,
                result: Err(error.clone()),
            },
            current_now,
        );
        let delay = CACHE_LOAD_RETRY_BASE_MS
            .saturating_mul(1u64 << (attempt - 1))
            .min(CACHE_LOAD_RETRY_MAX_MS);
        let retry_after = current_now.saturating_add(delay);
        assert_eq!(
            value.history_load_state(key),
            CacheLoadState::TemporaryFailure {
                attempts: attempt,
                retry_after,
                last_error: error.clone(),
            }
        );
        assert!(
            value
                .derived_history()
                .get(&key)
                .is_none_or(VecDeque::is_empty),
            "failed cache read must not load history"
        );
        let _ = value.history(OptionsUnderlying::Btc, &config, 60, current_now);
        assert!(
            value
                .take_cache_load_requests(current_now.saturating_add(delay.saturating_sub(1)))
                .is_empty(),
            "backoff must block early retries"
        );
        if attempt < CACHE_LOAD_MAX_ATTEMPTS {
            let requests = value.take_cache_load_requests(retry_after);
            assert_eq!(requests.len(), 1);
            assert!(matches!(
                &requests[0],
                GexCacheLoadRequest::GexHistory { key: request_key, .. } if *request_key == key
            ));
            assert!(matches!(
                value.history_load_state(key),
                CacheLoadState::Loading { attempts, .. } if attempts == attempt
            ));
            current_now = retry_after;
        } else {
            let later = retry_after.saturating_add(CACHE_LOAD_RETRY_MAX_MS.saturating_mul(10));
            let _ = value.history(OptionsUnderlying::Btc, &config, 60, later);
            assert!(
                value.take_cache_load_requests(later).is_empty(),
                "exhausted load must stop retrying"
            );
            assert_eq!(
                value.history_load_state(key),
                CacheLoadState::TemporaryFailure {
                    attempts: CACHE_LOAD_MAX_ATTEMPTS,
                    retry_after,
                    last_error: error.clone(),
                }
            );

            // Reconnect resets exhausted failures and allows a fresh retry.
            value.reconnect();
            assert_eq!(
                value.history_load_state(key),
                CacheLoadState::TemporaryFailure {
                    attempts: 0,
                    retry_after: UnixMs::ZERO,
                    last_error: error.clone(),
                }
            );
            let requests = value.take_cache_load_requests(later);
            assert_eq!(requests.len(), 1);
            let (retry_epoch, retry_cache_epoch) = request_epochs(&requests[0]);
            assert!(matches!(
                value.history_load_state(key),
                CacheLoadState::Loading { attempts: 0, .. }
            ));
            let persisted = (*heatmap_snapshot(later.saturating_sub(1_000), key.model)).clone();
            value.complete_cache_load(
                GexCacheLoadResult::GexHistory {
                    key,
                    epoch: retry_epoch,
                    cache_epoch: retry_cache_epoch,
                    result: Ok((
                        GexHistoryCacheRead {
                            snapshots: vec![persisted],
                            ..GexHistoryCacheRead::default()
                        },
                        GexHistoryCacheRead::default(),
                    )),
                },
                later,
            );
            assert_eq!(value.history_load_state(key), CacheLoadState::Loaded);
            assert_eq!(
                value
                    .history(OptionsUnderlying::Btc, &config, 60, later)
                    .len(),
                1
            );
            assert!(
                value.take_cache_load_requests(later).is_empty(),
                "Loaded must not enqueue another cache read"
            );
            value.reconnect();
            assert_eq!(value.history_load_state(key), CacheLoadState::Loaded);
            assert!(value.take_cache_load_requests(later).is_empty());
        }
    }
}

#[test]
fn proxy_and_derive_cache_failures_do_not_mark_loaded_and_retry() {
    let now = UnixMs::new(1_800_600_000_000);
    let mut value = coordinator();
    value.enable_persistent_cache_for_test();

    let _ = value.proxy_history(OptionsUnderlying::Btc, now);
    let requests = value.take_cache_load_requests(now);
    let (epoch, cache_epoch) = request_epochs(&requests[0]);
    value.complete_cache_load(
        GexCacheLoadResult::ProxyHistory {
            underlying: OptionsUnderlying::Btc,
            epoch,
            cache_epoch,
            result: Err(CacheReadError::QueueSaturated),
        },
        now,
    );
    assert_eq!(
        value.proxy_load_state(OptionsUnderlying::Btc),
        CacheLoadState::TemporaryFailure {
            attempts: 1,
            retry_after: now.saturating_add(CACHE_LOAD_RETRY_BASE_MS),
            last_error: CacheReadError::QueueSaturated,
        }
    );
    assert!(value.proxy_history(OptionsUnderlying::Btc, now).is_empty());
    let retry_at = now.saturating_add(CACHE_LOAD_RETRY_BASE_MS);
    assert!(
        value
            .take_cache_load_requests(retry_at.saturating_sub(1))
            .is_empty()
    );
    let requests = value.take_cache_load_requests(retry_at);
    assert_eq!(requests.len(), 1);
    let (retry_epoch, retry_cache_epoch) = request_epochs(&requests[0]);
    assert!(matches!(
        value.proxy_load_state(OptionsUnderlying::Btc),
        CacheLoadState::Loading { attempts: 1, .. }
    ));
    value.complete_cache_load(
        GexCacheLoadResult::ProxyHistory {
            underlying: OptionsUnderlying::Btc,
            epoch: retry_epoch,
            cache_epoch: retry_cache_epoch,
            result: Ok(CacheRecord::Found(vec![proxy_point(
                retry_at.as_u64() as i64,
                3.0,
            )])),
        },
        retry_at,
    );
    assert_eq!(
        value.proxy_load_state(OptionsUnderlying::Btc),
        CacheLoadState::Loaded
    );
    assert_eq!(
        value.proxy_history(OptionsUnderlying::Btc, retry_at).len(),
        1
    );

    value.set_consumers([OptionsUnderlying::Eth]);
    let requests = value.take_cache_load_requests(retry_at);
    let (derive_epoch, derive_cache_epoch) = request_epochs(&requests[0]);
    value.complete_cache_load(
        GexCacheLoadResult::DeriveTrades {
            underlying: OptionsUnderlying::Eth,
            epoch: derive_epoch,
            cache_epoch: derive_cache_epoch,
            result: Err(CacheReadError::WorkerUnavailable),
        },
        retry_at,
    );
    assert_eq!(
        value.derive_load_state(OptionsUnderlying::Eth),
        CacheLoadState::TemporaryFailure {
            attempts: 1,
            retry_after: retry_at.saturating_add(CACHE_LOAD_RETRY_BASE_MS),
            last_error: CacheReadError::WorkerUnavailable,
        }
    );
    assert_eq!(
        value.derive_freshness(OptionsUnderlying::Eth, retry_at),
        GexFreshness::Loading
    );
    let derive_retry_at = retry_at.saturating_add(CACHE_LOAD_RETRY_BASE_MS);
    let requests = value.take_cache_load_requests(derive_retry_at);
    assert_eq!(requests.len(), 1);
    let (derive_retry_epoch, derive_retry_cache_epoch) = request_epochs(&requests[0]);
    assert!(matches!(
        value.derive_load_state(OptionsUnderlying::Eth),
        CacheLoadState::Loading { attempts: 1, .. }
    ));
    value.complete_cache_load(
        GexCacheLoadResult::DeriveTrades {
            underlying: OptionsUnderlying::Eth,
            epoch: derive_retry_epoch,
            cache_epoch: derive_retry_cache_epoch,
            result: Ok(CacheRecord::Found(vec![stale_derive_trade(
                derive_retry_at,
            )])),
        },
        derive_retry_at,
    );
    assert_eq!(
        value.derive_load_state(OptionsUnderlying::Eth),
        CacheLoadState::Loaded
    );
    assert_eq!(
        value.derive_freshness(OptionsUnderlying::Eth, derive_retry_at),
        GexFreshness::Stale
    );
}

#[test]
fn missing_cache_records_map_to_loaded_empty() {
    let now = UnixMs::new(1_800_700_000_000);
    let mut value = coordinator();
    value.enable_persistent_cache_for_test();
    let _ = value.proxy_history(OptionsUnderlying::Btc, now);
    let requests = value.take_cache_load_requests(now);
    let (epoch, cache_epoch) = request_epochs(&requests[0]);
    value.complete_cache_load(
        GexCacheLoadResult::ProxyHistory {
            underlying: OptionsUnderlying::Btc,
            epoch,
            cache_epoch,
            result: Ok(CacheRecord::Missing),
        },
        now,
    );
    assert_eq!(
        value.proxy_load_state(OptionsUnderlying::Btc),
        CacheLoadState::LoadedEmpty
    );
    let later = now.saturating_add(CACHE_LOAD_RETRY_MAX_MS.saturating_mul(10));
    let _ = value.proxy_history(OptionsUnderlying::Btc, later);
    assert!(value.take_cache_load_requests(later).is_empty());

    let mut value = coordinator();
    value.enable_persistent_cache_for_test();
    value.set_consumers([OptionsUnderlying::Btc]);
    let requests = value.take_cache_load_requests(now);
    let (epoch, cache_epoch) = request_epochs(&requests[0]);
    value.complete_cache_load(
        GexCacheLoadResult::DeriveTrades {
            underlying: OptionsUnderlying::Btc,
            epoch,
            cache_epoch,
            result: Ok(CacheRecord::Missing),
        },
        now,
    );
    assert_eq!(
        value.derive_load_state(OptionsUnderlying::Btc),
        CacheLoadState::LoadedEmpty
    );
    let later = now.saturating_add(CACHE_LOAD_RETRY_MAX_MS.saturating_mul(10));
    assert!(value.take_cache_load_requests(later).is_empty());
}

#[test]
fn corrupt_cache_records_map_to_invalid_without_retrying() {
    let now = UnixMs::new(1_800_710_000_000);
    let later = now.saturating_add(CACHE_LOAD_RETRY_MAX_MS.saturating_mul(10));

    let mut value = coordinator();
    value.enable_persistent_cache_for_test();
    let _ = value.proxy_history(OptionsUnderlying::Btc, now);
    let requests = value.take_cache_load_requests(now);
    let (epoch, cache_epoch) = request_epochs(&requests[0]);
    value.complete_cache_load(
        GexCacheLoadResult::ProxyHistory {
            underlying: OptionsUnderlying::Btc,
            epoch,
            cache_epoch,
            result: Ok(CacheRecord::Invalid {
                kind: CacheInvalidKind::Corrupt,
            }),
        },
        now,
    );
    assert_eq!(
        value.proxy_load_state(OptionsUnderlying::Btc),
        CacheLoadState::Invalid
    );
    let _ = value.proxy_history(OptionsUnderlying::Btc, later);
    assert!(
        value.take_cache_load_requests(later).is_empty(),
        "Invalid proxy cache load must not retry"
    );
    value.reconnect();
    assert_eq!(
        value.proxy_load_state(OptionsUnderlying::Btc),
        CacheLoadState::Invalid
    );
    assert!(value.take_cache_load_requests(later).is_empty());

    let mut value = coordinator();
    value.enable_persistent_cache_for_test();
    value.set_consumers([OptionsUnderlying::Btc]);
    let requests = value.take_cache_load_requests(now);
    let (epoch, cache_epoch) = request_epochs(&requests[0]);
    value.complete_cache_load(
        GexCacheLoadResult::DeriveTrades {
            underlying: OptionsUnderlying::Btc,
            epoch,
            cache_epoch,
            result: Ok(CacheRecord::Invalid {
                kind: CacheInvalidKind::KeyMismatch,
            }),
        },
        now,
    );
    assert_eq!(
        value.derive_load_state(OptionsUnderlying::Btc),
        CacheLoadState::Invalid
    );
    let _ = value.derive_freshness(OptionsUnderlying::Btc, later);
    assert!(value.take_cache_load_requests(later).is_empty());

    let mut value = coordinator();
    value.enable_persistent_cache_for_test();
    let (key, config) = cache_history_key(OptionsUnderlying::Btc);
    let _ = value.history(OptionsUnderlying::Btc, &config, 60, now);
    let requests = value.take_cache_load_requests(now);
    let (epoch, cache_epoch) = request_epochs(&requests[0]);
    value.complete_cache_load(
        GexCacheLoadResult::GexHistory {
            key,
            epoch,
            cache_epoch,
            result: Ok((
                GexHistoryCacheRead {
                    corrupt_buckets: 2,
                    ..GexHistoryCacheRead::default()
                },
                GexHistoryCacheRead {
                    corrupt_buckets: 1,
                    ..GexHistoryCacheRead::default()
                },
            )),
        },
        now,
    );
    assert_eq!(value.history_load_state(key), CacheLoadState::Invalid);
    assert!(
        value
            .derived_history()
            .get(&key)
            .is_none_or(VecDeque::is_empty),
        "invalid history must not load snapshots"
    );
    let _ = value.history(OptionsUnderlying::Btc, &config, 60, later);
    assert!(
        value.take_cache_load_requests(later).is_empty(),
        "Invalid history cache load must not retry"
    );
    value.reconnect();
    assert_eq!(value.history_load_state(key), CacheLoadState::Invalid);
    assert!(value.take_cache_load_requests(later).is_empty());
}

#[test]
fn storage_cache_read_failures_map_to_temporary_failure_and_retry() {
    let now = UnixMs::new(1_800_720_000_000);
    let mut value = coordinator();
    value.enable_persistent_cache_for_test();
    let _ = value.proxy_history(OptionsUnderlying::Btc, now);
    let requests = value.take_cache_load_requests(now);
    let (epoch, cache_epoch) = request_epochs(&requests[0]);
    let storage_error = CacheReadError::Storage(CacheStorageError::new(
        "read_gex_proxy_history",
        "redb read failed",
    ));
    value.complete_cache_load(
        GexCacheLoadResult::ProxyHistory {
            underlying: OptionsUnderlying::Btc,
            epoch,
            cache_epoch,
            result: Err(storage_error.clone()),
        },
        now,
    );
    assert_eq!(
        value.proxy_load_state(OptionsUnderlying::Btc),
        CacheLoadState::TemporaryFailure {
            attempts: 1,
            retry_after: now.saturating_add(CACHE_LOAD_RETRY_BASE_MS),
            last_error: storage_error.clone(),
        }
    );
    assert!(value.proxy_history(OptionsUnderlying::Btc, now).is_empty());
    let retry_at = now.saturating_add(CACHE_LOAD_RETRY_BASE_MS);
    assert!(
        value
            .take_cache_load_requests(retry_at.saturating_sub(1))
            .is_empty()
    );
    let requests = value.take_cache_load_requests(retry_at);
    assert_eq!(requests.len(), 1);
    assert!(matches!(
        value.proxy_load_state(OptionsUnderlying::Btc),
        CacheLoadState::Loading { attempts: 1, .. }
    ));

    let (key, config) = cache_history_key(OptionsUnderlying::Btc);
    let mut value = coordinator();
    value.enable_persistent_cache_for_test();
    let _ = value.history(OptionsUnderlying::Btc, &config, 60, now);
    let requests = value.take_cache_load_requests(now);
    let (epoch, cache_epoch) = request_epochs(&requests[0]);
    let history_error = CacheReadError::Storage(CacheStorageError::new(
        "read_gex_history_detailed",
        "redb read failed",
    ));
    value.complete_cache_load(
        GexCacheLoadResult::GexHistory {
            key,
            epoch,
            cache_epoch,
            result: Err(history_error.clone()),
        },
        now,
    );
    assert_eq!(
        value.history_load_state(key),
        CacheLoadState::TemporaryFailure {
            attempts: 1,
            retry_after: now.saturating_add(CACHE_LOAD_RETRY_BASE_MS),
            last_error: history_error,
        }
    );
    assert!(
        value
            .derived_history()
            .get(&key)
            .is_none_or(VecDeque::is_empty)
    );
}

#[test]
fn stale_cache_load_results_and_failures_are_ignored_after_mid_load_invalidation() {
    let _epoch_guard = crate::connector::persistent_cache::CACHE_EPOCH_TEST_LOCK
        .lock()
        .unwrap();
    let _writer_guard = writer_test_guard();
    let now = UnixMs::new(1_800_800_000_000);
    let mut value = coordinator();
    value.enable_persistent_cache_for_test();
    let (key, config) = cache_history_key(OptionsUnderlying::Btc);

    let _ = value.history(OptionsUnderlying::Btc, &config, 60, now);
    let requests = value.take_cache_load_requests(now);
    let (stale_epoch, stale_cache_epoch) = request_epochs(&requests[0]);
    assert!(matches!(
        value.history_load_state(key),
        CacheLoadState::Loading { .. }
    ));

    value.invalidate_persistent().unwrap();
    assert_eq!(value.history_load_state(key), CacheLoadState::NotRequested);
    assert!(value.take_cache_load_requests(now).is_empty());

    let _ = value.history(OptionsUnderlying::Btc, &config, 60, now);
    let requests = value.take_cache_load_requests(now);
    let (fresh_epoch, fresh_cache_epoch) = request_epochs(&requests[0]);
    assert!(fresh_epoch > stale_epoch);
    assert!(matches!(
        value.history_load_state(key),
        CacheLoadState::Loading { epoch, .. } if epoch == fresh_epoch
    ));

    let snapshot = (*heatmap_snapshot(now.saturating_sub(1_000), key.model)).clone();
    value.complete_cache_load(
        GexCacheLoadResult::GexHistory {
            key,
            epoch: stale_epoch,
            cache_epoch: stale_cache_epoch,
            result: Ok((
                GexHistoryCacheRead {
                    snapshots: vec![snapshot.clone()],
                    ..GexHistoryCacheRead::default()
                },
                GexHistoryCacheRead::default(),
            )),
        },
        now,
    );
    assert!(value.derived_history().is_empty());
    assert!(matches!(
        value.history_load_state(key),
        CacheLoadState::Loading { epoch, .. } if epoch == fresh_epoch
    ));

    value.complete_cache_load(
        GexCacheLoadResult::GexHistory {
            key,
            epoch: stale_epoch,
            cache_epoch: stale_cache_epoch,
            result: Err(CacheReadError::QueueSaturated),
        },
        now,
    );
    assert_eq!(
        value.history_load_state(key),
        CacheLoadState::Loading {
            epoch: fresh_epoch,
            cache_epoch: fresh_cache_epoch,
            attempts: 0
        }
    );

    value.complete_cache_load(
        GexCacheLoadResult::GexHistory {
            key,
            epoch: fresh_epoch,
            cache_epoch: fresh_cache_epoch.saturating_add(1),
            result: Err(CacheReadError::WorkerUnavailable),
        },
        now,
    );
    assert_eq!(
        value.history_load_state(key),
        CacheLoadState::Loading {
            epoch: fresh_epoch,
            cache_epoch: fresh_cache_epoch,
            attempts: 0
        }
    );

    value.complete_cache_load(
        GexCacheLoadResult::GexHistory {
            key,
            epoch: fresh_epoch,
            cache_epoch: fresh_cache_epoch,
            result: Ok((
                GexHistoryCacheRead {
                    snapshots: vec![snapshot],
                    ..GexHistoryCacheRead::default()
                },
                GexHistoryCacheRead::default(),
            )),
        },
        now,
    );
    assert_eq!(value.history_load_state(key), CacheLoadState::Loaded);
    assert_eq!(
        value.derived_history().get(&key).map(VecDeque::len),
        Some(1)
    );

    // Duplicate completion after Loaded must be ignored.
    value.complete_cache_load(
        GexCacheLoadResult::GexHistory {
            key,
            epoch: fresh_epoch,
            cache_epoch: fresh_cache_epoch,
            result: Err(CacheReadError::QueueSaturated),
        },
        now,
    );
    assert_eq!(value.history_load_state(key), CacheLoadState::Loaded);
}

fn temp_cache_path(label: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "flowsurface-gex-{label}-{}-{}.json",
        std::process::id(),
        uuid::Uuid::new_v4()
    ))
}

fn temp_files_for(path: &std::path::Path) -> Vec<std::path::PathBuf> {
    let Some(parent) = path.parent() else {
        return Vec::new();
    };
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return Vec::new();
    };
    let prefix = format!("{name}.");
    std::fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|candidate| {
            candidate
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(".tmp"))
        })
        .collect()
}

fn poll_gex_future_once<F: std::future::Future>(
    future: &mut std::pin::Pin<Box<F>>,
) -> Option<F::Output> {
    use std::task::{Context, Poll, Wake, Waker};
    struct NoopWake;
    impl Wake for NoopWake {
        fn wake(self: Arc<Self>) {}
    }
    let waker = Waker::from(Arc::new(NoopWake));
    let mut cx = Context::from_waker(&waker);
    match future.as_mut().poll(&mut cx) {
        Poll::Ready(output) => Some(output),
        Poll::Pending => None,
    }
}

fn block_on_gex_future<F: std::future::Future>(future: F) -> F::Output {
    let mut future = Box::pin(future);
    loop {
        if let Some(output) = poll_gex_future_once(&mut future) {
            return output;
        }
        std::thread::yield_now();
    }
}

fn fill_writer_queue(fill_path: &std::path::Path, count: usize) {
    for revision in 0..count as u64 {
        let save = PendingGexSave::new(1, 0, revision + 2, fill_path.to_path_buf(), Vec::new());
        let mut future = Box::pin(save.write());
        assert!(
            poll_gex_future_once(&mut future).is_none(),
            "writer queue accepted {revision} of {count} fill saves"
        );
    }
}

fn stale_derive_trade(now: UnixMs) -> exchange::options::derive::DeriveMakerTrade {
    exchange::options::derive::DeriveMakerTrade {
        trade_id: "stale-trade".into(),
        key: exchange::options::OptionContractMatchKey {
            underlying: OptionsUnderlying::Btc,
            expiry_utc_day: 30_000,
            strike_cents: 10_000_000,
            right: OptionRight::Call,
        },
        expiration_timestamp: UnixMs::new(2_000_000_000_000),
        timestamp: now,
        side: exchange::options::derive::DeriveMakerSide::Buy,
        amount: 1.0,
        mark_price: 0.1,
        index_price: 100_000.0,
    }
}

#[test]
fn pre_invalidation_fetch_completions_are_rejected_and_active_subscribers_reschedule() {
    let now = UnixMs::new(1_800_300_000_000);
    let mut value = coordinator();
    value.set_consumers([
        GexConsumer::from(OptionsUnderlying::Btc),
        GexConsumer::from(OptionsUnderlying::Eth),
        GexConsumer::from(GexSource::xaut_gld()),
    ]);
    let btc_key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
    let eth_key = OptionsChainKey::deribit(OptionsUnderlying::Eth);
    let initial_epoch = value.persistence_epoch();
    seed_instruments(&mut value, now);

    let contract = instrument();
    let derive_instrument = DeriveOptionInstrument {
        instrument_name: contract.instrument_name.clone(),
        key: exchange::options::OptionContractMatchKey::new(
            contract.underlying,
            contract.expiration_timestamp,
            contract.strike,
            contract.right,
        )
        .expect("key"),
        expiration_timestamp: contract.expiration_timestamp,
    };
    let epoch = value.persistence_epoch();
    value.complete_derive_instruments(
        DeriveInstrumentsFetchResult {
            underlying: OptionsUnderlying::Btc,
            epoch,
            result: Ok(vec![derive_instrument.clone()]),
        },
        now,
    );

    value.reconnect();
    let deribit_due = value.due_fetches(now, true);
    assert!(deribit_due.contains(&GexFetchKind::Snapshot(btc_key)));
    assert!(deribit_due.contains(&GexFetchKind::Instruments(eth_key)));
    assert!(value.due_fetches(now, true).is_empty());

    let proxy_due = value.due_proxy_fetches(now, true);
    assert!(proxy_due.contains(&OptionsUnderlying::Btc));
    assert!(value.due_proxy_fetches(now, true).is_empty());

    let derive_instrument_due = value.due_derive_instrument_fetches(now, true);
    assert!(derive_instrument_due.contains(&OptionsUnderlying::Btc));
    assert!(value.due_derive_instrument_fetches(now, true).is_empty());

    let derive_trade_due = value.due_derive_trade_fetches(now, true);
    assert!(
        derive_trade_due
            .iter()
            .any(|request| request.underlying == OptionsUnderlying::Btc)
    );
    assert!(value.due_derive_trade_fetches(now, true).is_empty());

    let quantwheel_due = value.due_quantwheel_fetches(now, true);
    assert!(
        quantwheel_due
            .iter()
            .any(|(underlying, _)| *underlying == OptionsUnderlying::Gld)
    );
    assert!(value.due_quantwheel_fetches(now, true).is_empty());

    let invalidation = value.begin_persistent_invalidation();
    let new_epoch = invalidation.epoch();
    assert!(new_epoch > initial_epoch);
    drop(invalidation);

    value.complete(
        GexFetchResult::Instruments {
            key: eth_key,
            epoch: initial_epoch,
            result: Ok(vec![instrument()]),
        },
        now,
    );
    value.complete(
        GexFetchResult::Snapshot {
            key: btc_key,
            epoch: initial_epoch,
            result: Ok(snapshot(now)),
        },
        now,
    );
    value.complete_proxy(
        proxy_completion(
            initial_epoch,
            OptionsUnderlying::Btc,
            Ok(GexProxyHistoryResponse {
                points: vec![proxy_point(now.as_u64() as i64, 99.0)],
                stale: false,
            }),
        ),
        now,
    );
    value.complete_derive_instruments(
        DeriveInstrumentsFetchResult {
            underlying: OptionsUnderlying::Eth,
            epoch: initial_epoch,
            result: Ok(vec![derive_instrument]),
        },
        now,
    );
    value.complete_derive_trades(
        DeriveTradesFetchResult {
            underlying: OptionsUnderlying::Btc,
            epoch: initial_epoch,
            result: Ok(vec![stale_derive_trade(now)]),
        },
        now,
    );
    value.complete_quantwheel_fetch(
        QuantWheelFetchCompletion {
            underlying: OptionsUnderlying::Gld,
            expiry_filter: GexExpiryFilter::SevenDays,
            epoch: initial_epoch,
            expiration_count: 1,
            resolved_expirations: Arc::from(["2026-01-01".to_string()]),
            result: Ok(quantwheel_source(now)),
            quota: None,
            rate_limited: false,
        },
        now,
    );

    assert!(value.instruments_for(eth_key).is_empty());
    assert!(!value.raw_snapshots().contains_key(&btc_key));
    assert!(
        value
            .take_persistent_save(now.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS))
            .is_none()
    );
    assert!(value.proxy_history(OptionsUnderlying::Btc, now).is_empty());
    assert!(
        value
            .derive_instruments_for(OptionsUnderlying::Eth)
            .is_empty()
    );
    assert_eq!(
        value.derive_freshness(OptionsUnderlying::Btc, now),
        GexFreshness::Loading
    );
    assert!(
        value
            .mapped_quantwheel(
                OptionsUnderlying::Gld,
                GexExpiryFilter::SevenDays,
                xaut_ticker(),
                4_000.0
            )
            .is_none()
    );
    assert_eq!(
        value.quantwheel_freshness(OptionsUnderlying::Gld, now),
        GexFreshness::Loading
    );

    let deribit_after = value.due_fetches(now, true);
    assert!(deribit_after.contains(&GexFetchKind::Instruments(eth_key)));
    assert!(deribit_after.contains(&GexFetchKind::Snapshot(btc_key)));
    let proxy_after = value.due_proxy_fetches(now, true);
    assert!(proxy_after.contains(&OptionsUnderlying::Btc));
    let derive_instrument_after = value.due_derive_instrument_fetches(now, true);
    assert!(derive_instrument_after.contains(&OptionsUnderlying::Btc));
    let derive_trade_after = value.due_derive_trade_fetches(now, true);
    assert!(
        derive_trade_after
            .iter()
            .any(|request| request.underlying == OptionsUnderlying::Btc)
    );
    let quantwheel_after = value.due_quantwheel_fetches(now, true);
    assert!(
        quantwheel_after
            .iter()
            .any(|(underlying, _)| *underlying == OptionsUnderlying::Gld)
    );

    value.complete(
        GexFetchResult::Snapshot {
            key: btc_key,
            epoch: new_epoch,
            result: Ok(snapshot(now)),
        },
        now,
    );
    assert!(value.raw_snapshots().contains_key(&btc_key));
}

#[test]
fn coordinator_recreation_same_path_saves_after_writes_and_after_invalidation() {
    let _writer_guard = writer_test_guard();
    let path = temp_cache_path("recreation");
    let now = UnixMs::new(1_800_700_000_000);
    let key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
    let mut first = GexDataCoordinator::new(path.clone());
    let epoch = first.persistence_epoch();
    first.complete(
        GexFetchResult::Snapshot {
            key,
            epoch,
            result: Ok(snapshot(now)),
        },
        now,
    );
    let due1 = now.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS);
    let save1 = first.take_persistent_save(due1).expect("first save");
    save1.write_inner().expect("first write");
    first.complete_persistent_save(save1.epoch(), save1.revision(), Ok(()), due1);
    assert_eq!(load_persistent_snapshots(&path)[0].observed_at, now);

    let mut second = GexDataCoordinator::new(path.clone());
    let t2 = now.saturating_add(10_000);
    let epoch = second.persistence_epoch();
    second.complete(
        GexFetchResult::Snapshot {
            key,
            epoch,
            result: Ok(snapshot(t2)),
        },
        t2,
    );
    let due2 = t2.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS);
    let save2 = second.take_persistent_save(due2).expect("recreated save");
    assert!(save2.epoch() > save1.epoch());
    save2
        .write_inner()
        .expect("recreated coordinator save must not be skipped");
    second.complete_persistent_save(save2.epoch(), save2.revision(), Ok(()), due2);
    assert_eq!(load_persistent_snapshots(&path)[0].observed_at, t2);

    let invalidation = second.begin_persistent_invalidation();
    assert!(invalidation.epoch() > save2.epoch());
    invalidation.write_inner().expect("invalidate");
    assert!(!path.exists());

    let mut third = GexDataCoordinator::new(path.clone());
    let t3 = now.saturating_add(20_000);
    let epoch = third.persistence_epoch();
    third.complete(
        GexFetchResult::Snapshot {
            key,
            epoch,
            result: Ok(snapshot(t3)),
        },
        t3,
    );
    let due3 = t3.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS);
    let save3 = third
        .take_persistent_save(due3)
        .expect("post-invalidation save");
    save3
        .write_inner()
        .expect("coordinator recreated after invalidation must save");
    third.complete_persistent_save(save3.epoch(), save3.revision(), Ok(()), due3);
    assert_eq!(load_persistent_snapshots(&path)[0].observed_at, t3);

    let stale = PendingGexSave::new(
        first.persistence_owner_id(),
        first.persistence_epoch(),
        99,
        path.clone(),
        vec![Arc::new(snapshot(now))],
    );
    stale
        .write_inner()
        .expect("stale older-coordinator write skipped");
    assert_eq!(load_persistent_snapshots(&path)[0].observed_at, t3);
    first
        .invalidate_persistent()
        .expect("stale older-coordinator invalidation skipped");
    assert!(path.exists());
    assert_eq!(load_persistent_snapshots(&path)[0].observed_at, t3);
    let _ = std::fs::remove_file(path);
}

#[test]
fn stale_save_acknowledgments_do_not_clear_newer_dirty_or_in_flight_state() {
    let now = UnixMs::new(1_800_800_000_000);
    let key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
    let mut value = coordinator();
    let epoch = value.persistence_epoch();
    value.complete(
        GexFetchResult::Snapshot {
            key,
            epoch,
            result: Ok(snapshot(now)),
        },
        now,
    );
    let due = now.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS);
    let first = value.take_persistent_save(due).expect("first save");
    let latest = now.saturating_add(500);
    let epoch = value.persistence_epoch();
    value.complete(
        GexFetchResult::Snapshot {
            key,
            epoch,
            result: Ok(snapshot(latest)),
        },
        latest,
    );

    value.complete_persistent_save(
        first.epoch().saturating_sub(1),
        first.revision(),
        Ok(()),
        latest,
    );
    assert!(
        value
            .take_persistent_save(latest.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS))
            .is_none(),
        "stale epoch acknowledgment must not clear in-flight tracking"
    );
    value.complete_persistent_save(
        first.epoch(),
        first.revision().saturating_add(1),
        Ok(()),
        latest,
    );
    assert!(
        value
            .take_persistent_save(latest.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS))
            .is_none(),
        "stale revision acknowledgment must not clear in-flight tracking"
    );

    value.complete_persistent_save(first.epoch(), first.revision(), Ok(()), latest);
    let second = value
        .take_persistent_save(latest.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS))
        .expect("newer dirty state must remain after first acknowledgment");
    assert_eq!(second.revision(), first.revision() + 1);

    value.complete_persistent_save(
        second.epoch(),
        second.revision(),
        Err("disk full".into()),
        latest,
    );
    assert!(
        value
            .take_persistent_save(latest.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS - 1))
            .is_none()
    );
    let retry = value
        .take_persistent_save(latest.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS))
        .expect("failed save remains dirty for retry");
    assert_eq!(retry.revision(), second.revision());
    value.complete_persistent_save(
        retry.epoch(),
        retry.revision(),
        Ok(()),
        latest.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS),
    );
    assert!(
        value
            .take_persistent_save(latest.saturating_add(2 * PERSISTENT_SAVE_DEBOUNCE_MS))
            .is_none()
    );
}

#[test]
fn atomic_replacement_failure_preserves_previous_valid_cache_and_cleans_temp_files() {
    let _writer_guard = writer_test_guard();
    let path = temp_cache_path("atomic-fault");
    let initial = UnixMs::new(1_800_600_000_000);
    let updated = UnixMs::new(1_800_600_001_000);
    PendingGexSave::new(1, 0, 1, path.clone(), vec![Arc::new(snapshot(initial))])
        .write_inner()
        .expect("initial save");
    let original = std::fs::read(&path).expect("previous cache");
    super::persistence::arm_atomic_replace_failure_for_test(&path);
    let failed =
        PendingGexSave::new(1, 0, 2, path.clone(), vec![Arc::new(snapshot(updated))]).write_inner();
    assert!(failed.is_err(), "injected replacement failure must surface");
    assert_eq!(
        std::fs::read(&path).expect("cache still readable"),
        original,
        "previous valid cache must remain byte-for-byte"
    );
    assert!(
        temp_files_for(&path).is_empty(),
        "failed replacement must remove its temp file"
    );
    PendingGexSave::new(1, 0, 3, path.clone(), vec![Arc::new(snapshot(updated))])
        .write_inner()
        .expect("later replacement succeeds");
    let loaded = load_persistent_snapshots(&path);
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].observed_at, updated);
    assert!(temp_files_for(&path).is_empty());
    let _ = std::fs::remove_file(path);
}

#[test]
fn writer_queue_saturation_reports_error_and_retains_dirty_state_for_retry() {
    let _writer_guard = writer_test_guard();
    let now = UnixMs::new(1_800_400_000_000);
    let gate_path = temp_cache_path("queue-gate");
    let fill_path = temp_cache_path("queue-fill");
    let coord_path = temp_cache_path("queue-coord");
    let gate = super::persistence::arm_writer_gate_for_test(&gate_path);
    let sentinel_path = gate_path.clone();
    let sentinel = std::thread::spawn(move || {
        PendingGexSave::new(1, 0, 1, sentinel_path, Vec::new()).write_inner()
    });
    gate.wait_started();
    fill_writer_queue(&fill_path, super::persistence::GEX_WRITER_QUEUE_CAPACITY);

    let overflow = PendingGexSave::new(1, 0, 999, fill_path.clone(), Vec::new());
    let overflow_error = block_on_gex_future(overflow.write())
        .expect_err("full writer queue must report an error cleanly");
    assert!(overflow_error.to_string().contains("queue is full"));

    let key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
    let mut value = GexDataCoordinator::new(coord_path.clone());
    let epoch = value.persistence_epoch();
    value.complete(
        GexFetchResult::Snapshot {
            key,
            epoch,
            result: Ok(snapshot(now)),
        },
        now,
    );
    let due = now.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS);
    let save = value.take_persistent_save(due).expect("dirty save");
    let save_epoch = save.epoch();
    let save_revision = save.revision();
    let error = block_on_gex_future(save.write()).expect_err("queue is still saturated");
    assert!(error.to_string().contains("queue is full"));
    value.complete_persistent_save(save_epoch, save_revision, Err(error.to_string()), due);
    assert!(
        value
            .take_persistent_save(due.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS - 1))
            .is_none()
    );
    let retry = value
        .take_persistent_save(due.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS))
        .expect("dirty state retained for retry");
    assert_eq!(retry.revision(), save_revision);

    gate.release();
    sentinel
        .join()
        .expect("sentinel thread")
        .expect("sentinel save");
    retry
        .write_inner()
        .expect("retry succeeds after queue drains");
    value.complete_persistent_save(
        retry.epoch(),
        retry.revision(),
        Ok(()),
        due.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS),
    );
    assert!(
        value
            .take_persistent_save(due.saturating_add(2 * PERSISTENT_SAVE_DEBOUNCE_MS))
            .is_none()
    );
    let loaded = load_persistent_snapshots(&coord_path);
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].observed_at, now);
    let _ = std::fs::remove_file(coord_path);
    let _ = std::fs::remove_file(fill_path);
    let _ = std::fs::remove_file(gate_path);
}

#[test]
fn async_invalidation_waits_for_queue_space_and_removes_cache_under_saturation() {
    let _writer_guard = writer_test_guard();
    let now = UnixMs::new(1_800_400_500_000);
    let cache_path = temp_cache_path("invalidate-sat");
    let gate_path = temp_cache_path("invalidate-gate");
    let fill_path = temp_cache_path("invalidate-fill");
    let key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
    let mut value = GexDataCoordinator::new(cache_path.clone());
    let epoch = value.persistence_epoch();
    value.complete(
        GexFetchResult::Snapshot {
            key,
            epoch,
            result: Ok(snapshot(now)),
        },
        now,
    );
    let save = value
        .take_persistent_save(now.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS))
        .expect("initial save");
    save.write_inner().expect("initial cache write");
    value.complete_persistent_save(
        save.epoch(),
        save.revision(),
        Ok(()),
        now.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS),
    );
    assert!(cache_path.exists());

    let gate = super::persistence::arm_writer_gate_for_test(&gate_path);
    let sentinel_path = gate_path.clone();
    let sentinel = std::thread::spawn(move || {
        PendingGexSave::new(1, 0, 1, sentinel_path, Vec::new()).write_inner()
    });
    gate.wait_started();
    fill_writer_queue(&fill_path, super::persistence::GEX_WRITER_QUEUE_CAPACITY);

    let invalidation = value.begin_persistent_invalidation();
    let mut invalidation_future = Box::pin(invalidation.write());
    assert!(
        poll_gex_future_once(&mut invalidation_future).is_none(),
        "invalidation must wait for queue space instead of failing"
    );
    gate.release();
    block_on_gex_future(invalidation_future)
        .expect("invalidation admitted by writer wakeup and succeeded");
    assert!(!cache_path.exists());
    sentinel
        .join()
        .expect("sentinel thread")
        .expect("sentinel save");
    let _ = std::fs::remove_file(cache_path);
    let _ = std::fs::remove_file(fill_path);
    let _ = std::fs::remove_file(gate_path);
}

#[test]
fn shutdown_drains_in_flight_async_save_and_persists_latest_dirty_state() {
    let _writer_guard = writer_test_guard();
    let path = temp_cache_path("shutdown-drain");
    let now = UnixMs::new(1_800_500_000_000);
    let key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
    let mut value = GexDataCoordinator::new(path.clone());
    let epoch = value.persistence_epoch();
    value.complete(
        GexFetchResult::Snapshot {
            key,
            epoch,
            result: Ok(snapshot(now)),
        },
        now,
    );
    let due = now.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS);
    let in_flight_save = value.take_persistent_save(due).expect("first save");
    let mut in_flight_future = Box::pin(in_flight_save.write());
    if let Some(result) = poll_gex_future_once(&mut in_flight_future) {
        result.expect("in-flight save");
    }
    let latest = now.saturating_add(500);
    let epoch = value.persistence_epoch();
    value.complete(
        GexFetchResult::Snapshot {
            key,
            epoch,
            result: Ok(snapshot(latest)),
        },
        latest,
    );

    value.flush_and_drain().expect("shutdown flush and drain");
    let loaded = load_persistent_snapshots(&path);
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].observed_at, latest);
    assert!(
        value
            .take_persistent_save(latest.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS))
            .is_none()
    );
    drop(in_flight_future);
    let _ = std::fs::remove_file(path);
}

#[test]
fn writer_panic_is_contained_and_writer_continues_processing() {
    let _writer_guard = writer_test_guard();
    let path = temp_cache_path("writer-panic");
    let now = UnixMs::new(1_801_000_000_000);
    super::persistence::arm_writer_panic_for_test(&path);
    let failed =
        PendingGexSave::new(7, 0, 1, path.clone(), vec![Arc::new(snapshot(now))]).write_inner();
    assert!(
        failed.is_err(),
        "panicked command must report worker failure"
    );
    assert!(!path.exists());
    PendingGexSave::new(7, 0, 2, path.clone(), vec![Arc::new(snapshot(now))])
        .write_inner()
        .expect("writer must stay alive after panic");
    assert_eq!(load_persistent_snapshots(&path).len(), 1);
    let _ = std::fs::remove_file(path);
}

#[test]
fn concurrent_saves_invalidations_and_recreations_on_same_path_remain_consistent() {
    let _writer_guard = writer_test_guard();
    let path = temp_cache_path("concurrency");
    let now = UnixMs::new(1_800_900_000_000);
    let barrier = Arc::new(std::sync::Barrier::new(3));
    let mut handles = Vec::new();
    for worker in 0..3u64 {
        let path = path.clone();
        let barrier = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            for iteration in 0..5u64 {
                let mut value = GexDataCoordinator::new(path.clone());
                let observed_at = now.saturating_add(worker * 1_000 + iteration * 10);
                let key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
                let epoch = value.persistence_epoch();
                value.complete(
                    GexFetchResult::Snapshot {
                        key,
                        epoch,
                        result: Ok(snapshot(observed_at)),
                    },
                    observed_at,
                );
                let due = observed_at.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS);
                if let Some(save) = value.take_persistent_save(due) {
                    let epoch = save.epoch();
                    let revision = save.revision();
                    let result = save.write_inner();
                    value.complete_persistent_save(
                        epoch,
                        revision,
                        result.map_err(|error| error.to_string()),
                        due,
                    );
                }
                if iteration % 2 == 1 {
                    let invalidation = value.begin_persistent_invalidation();
                    let _ = invalidation.write_inner();
                }
            }
        }));
    }
    for handle in handles {
        handle.join().expect("worker thread");
    }

    let final_time = now.saturating_add(100_000);
    let key = OptionsChainKey::deribit(OptionsUnderlying::Btc);
    let mut fresh = GexDataCoordinator::new(path.clone());
    let epoch = fresh.persistence_epoch();
    fresh.complete(
        GexFetchResult::Snapshot {
            key,
            epoch,
            result: Ok(snapshot(final_time)),
        },
        final_time,
    );
    let due = final_time.saturating_add(PERSISTENT_SAVE_DEBOUNCE_MS);
    let save = fresh.take_persistent_save(due).expect("fresh final save");
    save.write_inner()
        .expect("fresh coordinator save after concurrency");
    fresh.complete_persistent_save(save.epoch(), save.revision(), Ok(()), due);
    let loaded = load_persistent_snapshots(&path);
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].observed_at, final_time);
    let _ = std::fs::remove_file(path);
}
