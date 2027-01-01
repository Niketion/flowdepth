//! Shared lifecycle and cache for per-market iceberg detector engines.

use data::orderflow::iceberg::{BinanceIcebergDetector, IcebergDetectorConfig, IcebergEvent};
use exchange::{TickerInfo, UnixMs, orderflow::OrderFlowEvent, unit::PriceStep};
use rustc_hash::FxHashMap;

const RELEASE_GRACE_MS: u64 = 5_000;
const COLLECT_GARBAGE_INTERVAL_MS: u64 = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DetectorKey {
    pub ticker_info: TickerInfo,
    pub tick_size: PriceStep,
}

struct SharedDetector {
    engine: BinanceIcebergDetector,
    consumers: usize,
    released_at: Option<UnixMs>,
}

#[derive(Default)]
pub struct IcebergDetectorRegistry {
    detectors: FxHashMap<DetectorKey, SharedDetector>,
    last_collect_garbage: Option<UnixMs>,
}

impl IcebergDetectorRegistry {
    pub fn sync_requirements(
        &mut self,
        requirements: Vec<(DetectorKey, IcebergDetectorConfig)>,
        now: UnixMs,
    ) {
        let mut desired: FxHashMap<DetectorKey, (usize, IcebergDetectorConfig)> =
            FxHashMap::default();
        for (key, config) in requirements
            .into_iter()
            .filter(|(_, config)| config.enabled)
        {
            let entry = desired.entry(key).or_insert((0, config));
            entry.0 = entry.0.saturating_add(1);
        }
        for (key, shared) in &mut self.detectors {
            if let Some((count, _)) = desired.remove(key) {
                shared.consumers = count;
                shared.released_at = None;
            } else if shared.consumers > 0 {
                shared.consumers = 0;
                shared.released_at = Some(now);
            }
        }
        for (key, (count, config)) in desired {
            match BinanceIcebergDetector::new(key.ticker_info, key.tick_size, config) {
                Ok(engine) => {
                    self.detectors.insert(
                        key,
                        SharedDetector {
                            engine,
                            consumers: count,
                            released_at: None,
                        },
                    );
                    log::info!(
                        "IcebergDetectorStarted | exchange={} ticker={} consumers={count}",
                        key.ticker_info.exchange(),
                        key.ticker_info.ticker
                    );
                }
                Err(reason) => log::debug!(
                    "IcebergDetectorUnsupported | ticker={} reason={reason}",
                    key.ticker_info.ticker
                ),
            }
        }
    }

    pub fn has_active_detectors(&self) -> bool {
        self.detectors.values().any(|shared| shared.consumers > 0)
    }

    pub fn ingest(&mut self, event: OrderFlowEvent) -> Vec<IcebergEvent> {
        let ticker = event.ticker_info().ticker;
        let mut outputs = Vec::new();
        for (key, shared) in &mut self.detectors {
            if key.ticker_info.ticker != ticker || shared.consumers == 0 {
                continue;
            }
            let engine_event = if event.ticker_info() == key.ticker_info {
                event.clone()
            } else {
                retarget_orderflow_event(&event, key.ticker_info)
            };
            outputs.extend(shared.engine.ingest(engine_event));
        }
        outputs
    }

    pub fn collect_garbage(&mut self, now: UnixMs) {
        if self
            .last_collect_garbage
            .is_some_and(|last| now.saturating_diff(last) < COLLECT_GARBAGE_INTERVAL_MS)
        {
            return;
        }
        self.last_collect_garbage = Some(now);
        self.detectors.retain(|key, shared| {
            let keep = shared.consumers > 0
                || shared
                    .released_at
                    .is_some_and(|released| now.saturating_diff(released) < RELEASE_GRACE_MS);
            if !keep {
                log::info!(
                    "IcebergDetectorStopped | exchange={} ticker={}",
                    key.ticker_info.exchange(),
                    key.ticker_info.ticker
                );
            }
            keep
        });
    }

    #[cfg(test)]
    fn detector_count(&self) -> usize {
        self.detectors.len()
    }
}

fn retarget_orderflow_event(event: &OrderFlowEvent, ticker_info: TickerInfo) -> OrderFlowEvent {
    let mut retargeted = event.clone();
    match &mut retargeted {
        OrderFlowEvent::Trade(trade) => trade.ticker_info = ticker_info,
        OrderFlowEvent::BookDelta(delta) => delta.ticker_info = ticker_info,
        OrderFlowEvent::Quality {
            ticker_info: event_info,
            ..
        }
        | OrderFlowEvent::Reconnect {
            ticker_info: event_info,
            ..
        } => *event_info = ticker_info,
    }
    retargeted
}

#[cfg(test)]
mod tests {
    use super::*;
    use exchange::{
        Ticker,
        adapter::Exchange,
        orderflow::{AggressorSide, NormalizedTradeEvent, OrderFlowDataQuality},
        unit::{Price, Qty},
    };

    fn key() -> DetectorKey {
        let ticker_info = TickerInfo::new(
            Ticker::new("BTCUSDT", Exchange::BinanceLinear),
            0.1,
            0.001,
            None,
        );
        DetectorKey {
            ticker_info,
            tick_size: ticker_info.min_ticksize.into(),
        }
    }

    #[test]
    fn active_flag_tracks_consumers_and_clears_on_release() {
        let mut registry = IcebergDetectorRegistry::default();
        let config = IcebergDetectorConfig {
            enabled: true,
            ..Default::default()
        };
        assert!(!registry.has_active_detectors());

        registry.sync_requirements(vec![(key(), config)], UnixMs::new(1_000));
        assert!(registry.has_active_detectors());

        registry.sync_requirements(Vec::new(), UnixMs::new(7_000));
        assert!(!registry.has_active_detectors());
    }

    #[test]
    fn collect_garbage_is_throttled_to_the_gc_interval() {
        let mut registry = IcebergDetectorRegistry::default();
        let config = IcebergDetectorConfig {
            enabled: true,
            ..Default::default()
        };
        registry.sync_requirements(vec![(key(), config)], UnixMs::new(1_000));
        registry.sync_requirements(Vec::new(), UnixMs::new(1_000));
        registry.collect_garbage(UnixMs::new(5_600));
        assert_eq!(registry.detector_count(), 1);
        registry.collect_garbage(UnixMs::new(6_000));
        assert_eq!(registry.detector_count(), 1);
        registry.collect_garbage(UnixMs::new(6_100));
        assert_eq!(registry.detector_count(), 0);
    }

    #[test]
    fn two_consumers_share_one_engine_and_last_release_expires_it() {
        let mut registry = IcebergDetectorRegistry::default();
        let config = IcebergDetectorConfig {
            enabled: true,
            ..Default::default()
        };
        registry.sync_requirements(vec![(key(), config), (key(), config)], UnixMs::new(1_000));
        assert_eq!(registry.detector_count(), 1);
        registry.sync_requirements(vec![(key(), config)], UnixMs::new(1_000));
        registry.collect_garbage(UnixMs::new(7_000));
        assert_eq!(registry.detector_count(), 1);
        registry.sync_requirements(Vec::new(), UnixMs::new(7_000));
        registry.collect_garbage(UnixMs::new(12_001));
        assert_eq!(registry.detector_count(), 0);
    }

    #[test]
    fn gap_reaches_active_detector_across_ticker_info_metadata_updates() {
        let registered = key();
        let updated_info = TickerInfo::new(registered.ticker_info.ticker, 0.5, 0.001, None);
        assert_ne!(updated_info, registered.ticker_info);
        let mut registry = IcebergDetectorRegistry::default();
        let config = IcebergDetectorConfig {
            enabled: true,
            ..Default::default()
        };
        registry.sync_requirements(vec![(registered, config)], UnixMs::new(1_000));
        assert!(registry.has_active_detectors());

        let trade_at = UnixMs::new(10_000);
        let _ = registry.ingest(OrderFlowEvent::Trade(NormalizedTradeEvent {
            ticker_info: updated_info,
            event_time: trade_at,
            trade_time: trade_at,
            receive_time: trade_at,
            trade_id: 1,
            price: Price::from_f64(100.0),
            quantity: Qty::from_f64(1.0),
            aggressor: AggressorSide::Buy,
        }));
        assert_eq!(
            registry
                .detectors
                .values()
                .next()
                .expect("active detector")
                .engine
                .buffered_count(),
            1,
            "trade with updated metadata must reach the engine"
        );

        let _ = registry.ingest(OrderFlowEvent::Quality {
            ticker_info: updated_info,
            at: UnixMs::new(10_500),
            quality: OrderFlowDataQuality::Gap,
        });
        assert_eq!(
            registry
                .detectors
                .values()
                .next()
                .expect("active detector")
                .engine
                .buffered_count(),
            0,
            "Gap must reach the active detector across TickerInfo metadata updates"
        );
    }
}
