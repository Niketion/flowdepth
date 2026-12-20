use super::Basis;
use super::aggr::time::DataPoint;
use exchange::unit::MinQtySize;
use exchange::unit::price::{Price, PriceStep};
use exchange::unit::qty::{Qty, SizeUnit, volume_size_unit};
use exchange::{TickerInfo, Timeframe, UnixMs, adapter::MarketKind, depth::Depth};

use rustc_hash::{FxBuildHasher, FxHashMap};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const CLEANUP_THRESHOLD: usize = 4800;

/// Heatmaps aggregate on time buckets. Recover incompatible persisted bases
/// by selecting the exchange's default supported heatmap timeframe.
pub fn normalize_basis(basis: Basis, ticker_info: TickerInfo) -> (Basis, Timeframe) {
    match basis {
        Basis::Time(timeframe) => (basis, timeframe),
        Basis::Tick(_) => {
            let normalized = Basis::default_heatmap_time(Some(ticker_info));
            let Basis::Time(timeframe) = normalized else {
                unreachable!("default heatmap basis must be time-based");
            };
            (normalized, timeframe)
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub enum TradeBubbleMode {
    Fixed,
    ByVolume,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct TradeBubbleConfig {
    pub mode: TradeBubbleMode,
    #[serde(deserialize_with = "TradeBubbleConfig::load_diameter_px")]
    pub diameter_px: u8,
    #[serde(deserialize_with = "TradeBubbleConfig::load_scale_pct")]
    pub scale_pct: u16,
}

impl TradeBubbleConfig {
    pub const DIAMETER: std::ops::RangeInclusive<u8> = 3..=24;
    pub const SCALE: std::ops::RangeInclusive<u16> = 10..=200;

    fn load_diameter_px<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
        let (min, max) = Self::DIAMETER.into_inner();
        Ok(i64::deserialize(d)?.clamp(min.into(), max.into()) as u8)
    }

    fn load_scale_pct<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u16, D::Error> {
        let (min, max) = Self::SCALE.into_inner();
        Ok(i64::deserialize(d)?.clamp(min.into(), max.into()) as u16)
    }
}

impl Default for TradeBubbleConfig {
    fn default() -> Self {
        Self {
            mode: TradeBubbleMode::ByVolume,
            diameter_px: 6,
            scale_pct: 100,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq)]
pub struct Config {
    pub trade_size_filter: f32,
    pub order_size_filter: f32,
    pub trade_bubbles: TradeBubbleConfig,
    pub trade_bubbles_3d: bool,
    pub coalescing: Option<CoalesceKind>,
    pub iceberg_detector: crate::orderflow::iceberg::IcebergDetectorConfig,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            trade_size_filter: 0.0,
            order_size_filter: 0.0,
            trade_bubbles: TradeBubbleConfig::default(),
            trade_bubbles_3d: false,
            coalescing: Some(CoalesceKind::Average(0.15)),
            iceberg_detector: crate::orderflow::iceberg::IcebergDetectorConfig::default(),
        }
    }
}

impl Serialize for Config {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        #[derive(Serialize)]
        struct ConfigWire {
            trade_size_filter: f32,
            order_size_filter: f32,
            trade_size_scale: Option<i32>,
            trade_bubbles: TradeBubbleConfig,
            trade_bubbles_3d: bool,
            coalescing: Option<CoalesceKind>,
            iceberg_detector: crate::orderflow::iceberg::IcebergDetectorConfig,
        }

        // Keep the legacy scale field so an older build still restores volume-scaled
        // or fixed bubble sizing after a rollback.
        let trade_size_scale = match self.trade_bubbles.mode {
            TradeBubbleMode::ByVolume => Some(i32::from(self.trade_bubbles.scale_pct)),
            TradeBubbleMode::Fixed => None,
        };

        ConfigWire {
            trade_size_filter: self.trade_size_filter,
            order_size_filter: self.order_size_filter,
            trade_size_scale,
            trade_bubbles: self.trade_bubbles,
            trade_bubbles_3d: self.trade_bubbles_3d,
            coalescing: self.coalescing,
            iceberg_detector: self.iceberg_detector,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Config {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        fn legacy_trade_size_scale<'de, D: serde::Deserializer<'de>>(
            d: D,
        ) -> Result<Option<Option<i32>>, D::Error> {
            Ok(Some(Option::<i32>::deserialize(d)?))
        }

        #[derive(Deserialize)]
        struct ConfigWire {
            #[serde(default)]
            trade_size_filter: f32,
            #[serde(default)]
            order_size_filter: f32,
            #[serde(default, deserialize_with = "legacy_trade_size_scale")]
            trade_size_scale: Option<Option<i32>>,
            #[serde(default)]
            trade_bubbles: Option<TradeBubbleConfig>,
            #[serde(default)]
            trade_bubbles_3d: bool,
            #[serde(default)]
            coalescing: Option<CoalesceKind>,
            #[serde(default)]
            iceberg_detector: crate::orderflow::iceberg::IcebergDetectorConfig,
        }

        let wire = ConfigWire::deserialize(deserializer)?;
        let trade_bubbles = wire
            .trade_bubbles
            .unwrap_or_else(|| match wire.trade_size_scale {
                Some(Some(scale_pct)) => TradeBubbleConfig {
                    mode: TradeBubbleMode::ByVolume,
                    scale_pct: scale_pct.clamp(
                        i32::from(*TradeBubbleConfig::SCALE.start()),
                        i32::from(*TradeBubbleConfig::SCALE.end()),
                    ) as u16,
                    ..TradeBubbleConfig::default()
                },
                Some(None) => TradeBubbleConfig {
                    mode: TradeBubbleMode::Fixed,
                    ..TradeBubbleConfig::default()
                },
                None => TradeBubbleConfig::default(),
            });

        Ok(Self {
            trade_size_filter: wire.trade_size_filter,
            order_size_filter: wire.order_size_filter,
            trade_bubbles,
            trade_bubbles_3d: wire.trade_bubbles_3d,
            coalescing: wire.coalescing,
            iceberg_detector: wire.iceberg_detector,
        })
    }
}

#[derive(Default)]
pub struct HeatmapDataPoint {
    pub grouped_trades: Box<[GroupedTrade]>,
    pub buy_sell: (Qty, Qty),
}

impl DataPoint for HeatmapDataPoint {
    fn add_trade(&mut self, trade: &exchange::Trade, step: PriceStep) {
        let grouped_price: Price = trade.price.round_to_side_step(trade.is_sell, step);

        match self
            .grouped_trades
            .binary_search_by(|probe| probe.compare_with(grouped_price, trade.is_sell))
        {
            Ok(index) => self.grouped_trades[index].qty += trade.qty,
            Err(index) => {
                let mut trades = self.grouped_trades.to_vec();
                trades.insert(
                    index,
                    GroupedTrade {
                        is_sell: trade.is_sell,
                        price: grouped_price,
                        qty: trade.qty,
                    },
                );
                self.grouped_trades = trades.into_boxed_slice();
            }
        }

        if trade.is_sell {
            self.buy_sell.1 += trade.qty;
        } else {
            self.buy_sell.0 += trade.qty;
        }
    }

    fn clear_trades(&mut self) {
        self.grouped_trades = Box::new([]);
        self.buy_sell = (Qty::default(), Qty::default());
    }

    fn last_trade_time(&self) -> Option<UnixMs> {
        None
    }

    fn first_trade_time(&self) -> Option<UnixMs> {
        None
    }

    fn kline(&self) -> Option<&exchange::Kline> {
        None
    }

    fn last_price(&self) -> Price {
        self.grouped_trades
            .last()
            .map_or(Price { units: 0 }, |t| t.price)
    }

    fn value_high(&self) -> Price {
        self.grouped_trades
            .iter()
            .map(|t| t.price)
            .max()
            .unwrap_or(Price::from_units(0))
    }

    fn value_low(&self) -> Price {
        self.grouped_trades
            .iter()
            .map(|t| t.price)
            .min()
            .unwrap_or(Price::from_units(0))
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub struct OrderRun {
    pub start_time: UnixMs,
    pub until_time: UnixMs,
    pub qty: Qty,
    pub is_bid: bool,
}

impl OrderRun {
    pub fn new(start_time: UnixMs, aggr_time: Timeframe, qty: Qty, is_bid: bool) -> Self {
        OrderRun {
            start_time,
            until_time: start_time.saturating_add(aggr_time.to_milliseconds()),
            qty,
            is_bid,
        }
    }

    pub fn with_range(&self, earliest: UnixMs, latest: UnixMs) -> Option<&OrderRun> {
        if self.start_time <= latest && self.until_time >= earliest {
            Some(self)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HistoricalDepth {
    price_levels: BTreeMap<Price, Vec<OrderRun>>,
    pub aggr_time: Timeframe,
    tick_size: PriceStep,
    min_order_qty: MinQtySize,
    last_snapshot_time: Option<UnixMs>,
}

impl HistoricalDepth {
    pub fn new(min_order_qty: MinQtySize, tick_size: PriceStep, aggr_time: Timeframe) -> Self {
        Self {
            price_levels: BTreeMap::new(),
            aggr_time,
            tick_size,
            min_order_qty,
            last_snapshot_time: None,
        }
    }

    #[inline]
    pub fn aggr_time_ms(&self) -> u64 {
        self.aggr_time.to_milliseconds()
    }

    pub fn insert_latest_depth(&mut self, depth: &Depth, time: UnixMs) {
        if let Some(prev_time) = self.last_snapshot_time
            && time < prev_time
        {
            return;
        }

        let aggr_time = self.aggr_time_ms();
        let has_snapshot_gap = self
            .last_snapshot_time
            .is_some_and(|prev_time| time > prev_time.saturating_add(aggr_time));

        self.process_side(&depth.bids, time, true, has_snapshot_gap);
        self.process_side(&depth.asks, time, false, has_snapshot_gap);
        self.last_snapshot_time = Some(time);
    }

    fn process_side(
        &mut self,
        side: &BTreeMap<Price, Qty>,
        time: UnixMs,
        is_bid: bool,
        has_snapshot_gap: bool,
    ) {
        let mut current_price = None;
        let mut current_qty = Qty::ZERO;

        let step = self.tick_size;

        for (price, qty) in side {
            let rounded_price = price.round_to_side_step(is_bid, step);
            if Some(rounded_price) == current_price {
                current_qty += *qty;
            } else {
                if let Some(price) = current_price {
                    self.update_price_level(time, price, current_qty, is_bid, has_snapshot_gap);
                }
                current_price = Some(rounded_price);
                current_qty = *qty;
            }
        }

        if let Some(price) = current_price {
            self.update_price_level(time, price, current_qty, is_bid, has_snapshot_gap);
        }
    }

    fn update_price_level(
        &mut self,
        time: UnixMs,
        price: Price,
        qty: Qty,
        is_bid: bool,
        has_snapshot_gap: bool,
    ) {
        let aggr_time = self.aggr_time;
        let price_level = self.price_levels.entry(price).or_default();

        match price_level.last_mut() {
            Some(last_run) if last_run.is_bid == is_bid => {
                if time > last_run.until_time {
                    if has_snapshot_gap {
                        if qty == last_run.qty {
                            last_run.until_time = time.saturating_add(aggr_time.to_milliseconds());
                            return;
                        }

                        last_run.until_time = time;
                    }

                    price_level.push(OrderRun::new(time, aggr_time, qty, is_bid));
                    return;
                }

                if qty == last_run.qty {
                    let new_until = time.saturating_add(aggr_time.to_milliseconds());
                    if new_until > last_run.until_time {
                        last_run.until_time = new_until;
                    }
                } else {
                    if last_run.until_time > time {
                        last_run.until_time = time;
                    }
                    price_level.push(OrderRun::new(time, aggr_time, qty, is_bid));
                }
            }
            Some(last_run) => {
                if last_run.until_time > time {
                    last_run.until_time = time;
                }
                price_level.push(OrderRun::new(time, aggr_time, qty, is_bid));
            }
            None => {
                price_level.push(OrderRun::new(time, aggr_time, qty, is_bid));
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.price_levels.is_empty()
    }

    pub fn iter_time_filtered(
        &self,
        earliest: UnixMs,
        latest: UnixMs,
        highest: Price,
        lowest: Price,
    ) -> impl Iterator<Item = (&Price, &Vec<OrderRun>)> {
        self.price_levels
            .range(lowest..=highest)
            .filter(move |(_, runs)| {
                runs.iter()
                    .any(|run| run.until_time >= earliest && run.start_time <= latest)
            })
    }

    pub fn latest_order_runs(
        &self,
        highest: Price,
        lowest: Price,
        latest_timestamp: UnixMs,
    ) -> impl Iterator<Item = (&Price, &OrderRun)> {
        self.price_levels
            .range(lowest..=highest)
            .filter_map(move |(price, runs)| {
                runs.last()
                    .filter(|run| run.until_time >= latest_timestamp)
                    .map(|run| (price, run))
            })
    }

    pub fn cleanup_old_price_levels(&mut self, oldest_time: UnixMs) {
        self.price_levels.iter_mut().for_each(|(_, runs)| {
            runs.retain(|run| run.until_time >= oldest_time);
        });

        self.price_levels.retain(|_, runs| !runs.is_empty());
    }

    pub fn coalesced_runs(
        &self,
        earliest: UnixMs,
        latest: UnixMs,
        highest: Price,
        lowest: Price,
        market_type: MarketKind,
        order_size_filter: f32,
        coalesce_kind: CoalesceKind,
    ) -> Vec<(Price, OrderRun)> {
        let mut result_runs = Vec::new();

        let size_in_quote_ccy = volume_size_unit() == SizeUnit::Quote;

        for (price_at_level, runs_at_price_level) in
            self.iter_time_filtered(earliest, latest, highest, lowest)
        {
            let candidate_runs = runs_at_price_level
                .iter()
                .filter(|run_ref| {
                    if !(run_ref.until_time >= earliest && run_ref.start_time <= latest) {
                        return false;
                    }
                    let order_size = market_type.qty_in_quote_value(
                        run_ref.qty,
                        *price_at_level,
                        size_in_quote_ccy,
                    );
                    order_size as f32 > order_size_filter
                })
                .collect::<Vec<&OrderRun>>();

            if candidate_runs.is_empty() {
                continue;
            }

            let mut current_accumulator_opt: Option<CoalescingRun> = None;

            for run_to_process_ref in candidate_runs {
                let run_to_process = *run_to_process_ref;

                if let Some(current_accumulator) = current_accumulator_opt.as_mut() {
                    let comparison_base_qty = current_accumulator.comparison_qty(&coalesce_kind);
                    let qty_within_threshold = coalesce_kind.is_within_lot_similarity(
                        comparison_base_qty,
                        run_to_process.qty,
                        self.min_order_qty,
                    );

                    if run_to_process.start_time <= current_accumulator.until_time
                        && run_to_process.is_bid == current_accumulator.is_bid
                        && qty_within_threshold
                    {
                        current_accumulator.merge_run(&run_to_process);
                    } else {
                        result_runs.push((
                            *price_at_level,
                            current_accumulator.to_order_run(&coalesce_kind),
                        ));
                        current_accumulator_opt = Some(CoalescingRun::new(&run_to_process));
                    }
                } else {
                    current_accumulator_opt = Some(CoalescingRun::new(&run_to_process));
                }
            }

            if let Some(accumulator) = current_accumulator_opt {
                result_runs.push((*price_at_level, accumulator.to_order_run(&coalesce_kind)));
            }
        }
        result_runs
    }

    pub fn query_grid_qtys(
        &self,
        center_time: UnixMs,
        center_price: Price,
        time_interval_offsets: &[i64],
        price_tick_offsets: &[i64],
        market_type: MarketKind,
        order_size_filter: f32,
        coalesce_kind: Option<CoalesceKind>,
    ) -> FxHashMap<(UnixMs, Price), (Qty, bool)> {
        let aggr_time_ms = self.aggr_time_ms();
        let aggr_time = self.aggr_time;

        let step = self.tick_size;

        let query_earliest_time = time_interval_offsets
            .iter()
            .map(|offset| center_time.offset_by_timeframe(aggr_time, *offset))
            .min()
            .unwrap_or(center_time);

        let query_latest_time = time_interval_offsets
            .iter()
            .map(|offset| center_time.offset_by_timeframe(aggr_time, *offset))
            .max()
            .map_or(center_time, |t| t.saturating_add(aggr_time_ms));

        let query_lowest = price_tick_offsets
            .iter()
            .copied()
            .min()
            .map_or(center_price, |offset| center_price.add_steps(offset, step));
        let query_highest = price_tick_offsets
            .iter()
            .copied()
            .max()
            .map_or(center_price, |offset| center_price.add_steps(offset, step));

        let runs_in_vicinity: Vec<(Price, OrderRun)> = if let Some(ck) = coalesce_kind {
            self.coalesced_runs(
                query_earliest_time,
                query_latest_time,
                query_highest,
                query_lowest,
                market_type,
                order_size_filter,
                ck,
            )
        } else {
            self.iter_time_filtered(
                query_earliest_time,
                query_latest_time,
                query_highest,
                query_lowest,
            )
            .flat_map(|(price_level, runs_at_price)| {
                runs_at_price.iter().map(move |run| (*price_level, *run))
            })
            .collect()
        };

        let capacity = time_interval_offsets.len() * price_tick_offsets.len();
        let mut grid_quantities: FxHashMap<(UnixMs, Price), (Qty, bool)> =
            FxHashMap::with_capacity_and_hasher(capacity, FxBuildHasher);
        for price_offset in price_tick_offsets {
            let target_price_key = center_price.add_steps(*price_offset, step);

            for time_offset in time_interval_offsets {
                let target_time_val = center_time.offset_by_timeframe(aggr_time, *time_offset);
                let current_grid_key = (target_time_val, target_price_key);

                for (run_price_level, run_data) in &runs_in_vicinity {
                    if *run_price_level == target_price_key
                        && run_data.start_time <= target_time_val
                        && run_data.until_time > target_time_val
                    {
                        grid_quantities.insert(current_grid_key, (run_data.qty, run_data.is_bid));
                        break;
                    }
                }
            }
        }
        grid_quantities
    }

    pub fn max_qty_in_range_raw(
        &self,
        earliest: UnixMs,
        latest: UnixMs,
        highest: Price,
        lowest: Price,
    ) -> Qty {
        let mut max_qty = Qty::ZERO;

        for (_price, runs) in self.price_levels.range(lowest..=highest) {
            for run in runs.iter() {
                if run.until_time < earliest || run.start_time > latest {
                    continue;
                }
                max_qty = max_qty.max(run.qty);
            }
        }

        max_qty
    }

    pub fn max_depth_qty_in_range(
        &self,
        earliest: UnixMs,
        latest: UnixMs,
        highest: Price,
        lowest: Price,
        market_type: MarketKind,
        order_size_filter: f32,
    ) -> Qty {
        let mut max_depth_qty = Qty::ZERO;
        let size_in_quote_ccy = volume_size_unit() == SizeUnit::Quote;

        for (price, runs) in self.price_levels.range(lowest..=highest) {
            for run in runs.iter() {
                if run.until_time < earliest || run.start_time > latest {
                    continue;
                }

                let order_size = market_type.qty_in_quote_value(run.qty, *price, size_in_quote_ccy);

                if order_size as f32 > order_size_filter {
                    max_depth_qty = max_depth_qty.max(run.qty);
                }
            }
        }

        max_depth_qty
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
pub enum CoalesceKind {
    First(f32),
    Average(f32),
    Max(f32),
}

impl CoalesceKind {
    pub fn threshold(&self) -> f32 {
        match self {
            CoalesceKind::Average(t) | CoalesceKind::First(t) | CoalesceKind::Max(t) => *t,
        }
    }

    pub fn with_threshold(&self, threshold: f32) -> Self {
        match self {
            CoalesceKind::First(_) => CoalesceKind::First(threshold),
            CoalesceKind::Average(_) => CoalesceKind::Average(threshold),
            CoalesceKind::Max(_) => CoalesceKind::Max(threshold),
        }
    }

    fn is_within_lot_similarity(
        self,
        base_qty: Qty,
        candidate_qty: Qty,
        min_qty: MinQtySize,
    ) -> bool {
        let ratio = self.threshold().max(0.0);

        if !ratio.is_finite() {
            return false;
        }

        let base_lots = base_qty.to_lots(min_qty).max(0);
        let candidate_lots = candidate_qty.to_lots(min_qty).max(0);

        if base_lots == 0 {
            return candidate_lots == 0;
        }

        let lots_diff = base_lots.abs_diff(candidate_lots) as f64;
        let allowed_diff = (base_lots as f64) * (ratio as f64);

        lots_diff <= allowed_diff
    }
}

impl PartialEq for CoalesceKind {
    fn eq(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

impl Eq for CoalesceKind {}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
pub struct CoalescingRun {
    pub start_time: UnixMs,
    pub until_time: UnixMs,
    pub is_bid: bool,
    pub qty_sum: Qty,
    pub run_count: u32,
    first_qty: Qty,
    max_qty: Qty,
}

impl CoalescingRun {
    pub fn new(run: &OrderRun) -> Self {
        let run_qty = run.qty;
        CoalescingRun {
            start_time: run.start_time,
            until_time: run.until_time,
            is_bid: run.is_bid,
            qty_sum: run_qty,
            run_count: 1,
            first_qty: run_qty,
            max_qty: run_qty,
        }
    }

    pub fn merge_run(&mut self, run: &OrderRun) {
        self.until_time = self.until_time.max(run.until_time);
        let run_qty = run.qty;
        self.qty_sum += run_qty;
        self.run_count += 1;
        self.max_qty = self.max_qty.max(run_qty);
    }

    pub fn comparison_qty(&self, kind: &CoalesceKind) -> Qty {
        match kind {
            CoalesceKind::Average(_) => self.current_average_qty(),
            CoalesceKind::Max(_) | CoalesceKind::First(_) => self.first_qty,
        }
    }

    pub fn current_average_qty(&self) -> Qty {
        if self.run_count == 0 {
            Qty::ZERO
        } else {
            let count = i64::from(self.run_count);
            let rounded_units = (self.qty_sum.units + (count / 2)) / count;
            Qty::from_units(rounded_units)
        }
    }

    pub fn to_order_run(&self, kind: &CoalesceKind) -> OrderRun {
        let final_qty = match kind {
            CoalesceKind::Average(_) => self.current_average_qty(),
            CoalesceKind::First(_) => self.first_qty,
            CoalesceKind::Max(_) => self.max_qty,
        };
        OrderRun {
            start_time: self.start_time,
            until_time: self.until_time,
            qty: final_qty,
            is_bid: self.is_bid,
        }
    }
}

#[derive(Default)]
pub struct QtyScale {
    pub max_trade_qty: Qty,
    pub max_aggr_volume: Qty,
    pub max_depth_qty: Qty,
}

#[derive(Debug, Clone)]
pub struct GroupedTrade {
    pub is_sell: bool,
    pub price: Price,
    pub qty: Qty,
}

impl GroupedTrade {
    pub fn compare_with(&self, price: Price, is_sell: bool) -> std::cmp::Ordering {
        if self.is_sell == is_sell {
            self.price.cmp(&price)
        } else {
            self.is_sell.cmp(&is_sell)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum HeatmapStudy {
    VolumeProfile(ProfileKind),
}

impl HeatmapStudy {
    pub const ALL: [HeatmapStudy; 1] = [HeatmapStudy::VolumeProfile(ProfileKind::VisibleRange)];
}

impl std::fmt::Display for HeatmapStudy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HeatmapStudy::VolumeProfile(kind) => {
                write!(f, "Volume Profile ({})", kind)
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum ProfileKind {
    FixedWindow(usize),
    #[default]
    VisibleRange,
}

impl std::fmt::Display for ProfileKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProfileKind::FixedWindow(_) => write!(f, "Fixed window"),
            ProfileKind::VisibleRange => write!(f, "Visible range"),
        }
    }
}

#[cfg(test)]
mod config_tests {
    use super::Config;

    use super::{TradeBubbleConfig, TradeBubbleMode};

    #[test]
    fn trade_bubbles_3d_is_backward_compatible_and_persistent() {
        let legacy: Config = serde_json::from_str(
            r#"{"trade_size_filter":0.0,"order_size_filter":0.0,"trade_size_scale":100,"coalescing":null}"#,
        )
        .unwrap();
        assert!(!legacy.trade_bubbles_3d);
        assert_eq!(legacy.trade_bubbles.mode, TradeBubbleMode::ByVolume);
        assert_eq!(legacy.trade_bubbles.scale_pct, 100);

        let fixed: Config = serde_json::from_str(
            r#"{"trade_size_filter":0.0,"order_size_filter":0.0,"trade_size_scale":null,"coalescing":null}"#,
        )
        .unwrap();
        assert_eq!(fixed.trade_bubbles.mode, TradeBubbleMode::Fixed);

        let configured = Config {
            trade_bubbles_3d: true,
            trade_bubbles: TradeBubbleConfig {
                mode: TradeBubbleMode::Fixed,
                diameter_px: 9,
                scale_pct: 150,
            },
            ..Config::default()
        };
        let decoded: Config =
            serde_json::from_str(&serde_json::to_string(&configured).unwrap()).unwrap();
        assert!(decoded.trade_bubbles_3d);
        assert_eq!(decoded.trade_bubbles, configured.trade_bubbles);
    }

    #[test]
    fn serialized_config_keeps_legacy_trade_size_scale_for_rollback() {
        let volume = Config {
            trade_bubbles: TradeBubbleConfig {
                mode: TradeBubbleMode::ByVolume,
                diameter_px: 9,
                scale_pct: 150,
            },
            ..Config::default()
        };
        let encoded = serde_json::to_value(volume).unwrap();
        assert_eq!(encoded["trade_size_scale"], serde_json::json!(150));

        let fixed = Config {
            trade_bubbles: TradeBubbleConfig {
                mode: TradeBubbleMode::Fixed,
                diameter_px: 9,
                scale_pct: 150,
            },
            ..Config::default()
        };
        let encoded = serde_json::to_value(fixed).unwrap();
        assert!(encoded["trade_size_scale"].is_null());
        let decoded: Config = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded.trade_bubbles, fixed.trade_bubbles);
    }
}
