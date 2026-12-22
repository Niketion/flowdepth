use crate::{
    MinTicksize, Price, UnixMs, serde_util,
    unit::qty::{Qty, QtyNormalization},
};

use serde::Deserializer;
use serde::de::Error as SerdeError;
use serde_json::Value;

use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Copy)]
pub struct DeOrder {
    pub price: f64,
    pub qty: f64,
}

impl<'de> serde::Deserialize<'de> for DeOrder {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        // can be either an array like ["price","qty", ...] or an object with keys "0" and "1"
        let value = Value::deserialize(deserializer)?;

        let price = match &value {
            Value::Array(arr) => arr.first().and_then(serde_util::value_as_f64),
            Value::Object(map) => map.get("0").and_then(serde_util::value_as_f64),
            _ => None,
        }
        .ok_or_else(|| SerdeError::custom("Order price not found or invalid"))?;

        let qty = match &value {
            Value::Array(arr) => arr.get(1).and_then(serde_util::value_as_f64),
            Value::Object(map) => map.get("1").and_then(serde_util::value_as_f64),
            _ => None,
        }
        .ok_or_else(|| SerdeError::custom("Order qty not found or invalid"))?;

        Ok(DeOrder { price, qty })
    }
}

pub struct DepthPayload {
    pub last_update_id: u64,
    pub time: UnixMs,
    pub bids: Vec<DeOrder>,
    pub asks: Vec<DeOrder>,
}

pub enum DepthUpdate {
    Snapshot(DepthPayload),
    Diff(DepthPayload),
}

#[derive(Clone, Default)]
pub struct Depth {
    pub bids: BTreeMap<Price, Qty>,
    pub asks: BTreeMap<Price, Qty>,
}

impl std::fmt::Debug for Depth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Depth")
            .field("bids", &self.bids.len())
            .field("asks", &self.asks.len())
            .finish()
    }
}

impl Depth {
    fn update_with_qty_norm(
        &mut self,
        diff: &DepthPayload,
        min_ticksize: MinTicksize,
        qty_norm: Option<QtyNormalization>,
    ) {
        Self::diff_price_levels(&mut self.bids, &diff.bids, min_ticksize, qty_norm);
        Self::diff_price_levels(&mut self.asks, &diff.asks, min_ticksize, qty_norm);
    }

    fn diff_price_levels(
        price_map: &mut BTreeMap<Price, Qty>,
        orders: &[DeOrder],
        min_ticksize: MinTicksize,
        qty_norm: Option<QtyNormalization>,
    ) {
        orders.iter().for_each(|order| {
            let normalized_qty = qty_norm
                .map(|normalizer| normalizer.normalize(order.qty, order.price))
                .unwrap_or(order.qty);

            let price = Price::from_f64(order.price).round_to_min_tick(min_ticksize);
            let qty = Qty::from_f64(normalized_qty);

            if qty.is_zero() {
                price_map.remove(&price);
            } else {
                price_map.insert(price, qty);
            }
        });
    }

    fn replace_all_with_qty_norm(
        &mut self,
        snapshot: &DepthPayload,
        min_ticksize: MinTicksize,
        qty_norm: Option<QtyNormalization>,
    ) {
        self.bids = snapshot
            .bids
            .iter()
            .map(|de_order| {
                let normalized_qty = qty_norm
                    .map(|normalizer| normalizer.normalize(de_order.qty, de_order.price))
                    .unwrap_or(de_order.qty);

                (
                    Price::from_f64(de_order.price).round_to_min_tick(min_ticksize),
                    Qty::from_f64(normalized_qty),
                )
            })
            .collect::<BTreeMap<Price, Qty>>();
        self.asks = snapshot
            .asks
            .iter()
            .map(|de_order| {
                let normalized_qty = qty_norm
                    .map(|normalizer| normalizer.normalize(de_order.qty, de_order.price))
                    .unwrap_or(de_order.qty);

                (
                    Price::from_f64(de_order.price).round_to_min_tick(min_ticksize),
                    Qty::from_f64(normalized_qty),
                )
            })
            .collect::<BTreeMap<Price, Qty>>();
    }

    pub fn mid_price(&self) -> Option<Price> {
        match (self.asks.first_key_value(), self.bids.last_key_value()) {
            (Some((ask_price, _)), Some((bid_price, _))) => Some((*ask_price + *bid_price) / 2),
            _ => None,
        }
    }
}

/// Local order-book cache fed by exchange depth snapshots and diffs.
///
/// # Examples
///
/// ```
/// use flowsurface_exchange::UnixMs;
/// use flowsurface_exchange::depth::{DeOrder, DepthPayload, DepthUpdate, LocalDepthCache};
/// use flowsurface_exchange::unit::{MinTicksize, Price};
///
/// let tick = MinTicksize::new(-2); // 0.01
/// let order = |price: f64, qty: f64| DeOrder { price, qty };
/// let mut cache = LocalDepthCache::default();
///
/// cache.update(
///     DepthUpdate::Snapshot(DepthPayload {
///         last_update_id: 1,
///         time: UnixMs::new(1_000),
///         bids: vec![order(100.0, 2.0), order(99.5, 1.0)],
///         asks: vec![order(100.5, 3.0)],
///     }),
///     tick,
/// );
/// assert_eq!(cache.depth.mid_price(), Some(Price::from_f64(100.25)));
///
/// // A diff with zero quantity removes the level from the book.
/// cache.update(
///     DepthUpdate::Diff(DepthPayload {
///         last_update_id: 2,
///         time: UnixMs::new(1_100),
///         bids: vec![order(100.0, 0.0)],
///         asks: vec![order(100.5, 4.0)],
///     }),
///     tick,
/// );
/// assert!(!cache.depth.bids.contains_key(&Price::from_f64(100.0)));
/// assert_eq!(cache.depth.asks.len(), 1);
/// assert_eq!(cache.depth.bids.len(), 1);
/// ```
#[derive(Default)]
pub struct LocalDepthCache {
    pub last_update_id: u64,
    pub time: UnixMs,
    pub depth: Arc<Depth>,
}

impl LocalDepthCache {
    pub fn update(&mut self, new_depth: DepthUpdate, min_ticksize: MinTicksize) {
        self.update_with_qty_norm(new_depth, min_ticksize, None);
    }

    pub fn update_with_qty_norm(
        &mut self,
        new_depth: DepthUpdate,
        min_ticksize: MinTicksize,
        qty_norm: Option<QtyNormalization>,
    ) {
        match new_depth {
            DepthUpdate::Snapshot(snapshot) => {
                self.last_update_id = snapshot.last_update_id;
                self.time = snapshot.time;

                let depth = Arc::make_mut(&mut self.depth);
                depth.replace_all_with_qty_norm(&snapshot, min_ticksize, qty_norm);
            }
            DepthUpdate::Diff(diff) => {
                self.last_update_id = diff.last_update_id;
                self.time = diff.time;

                let depth = Arc::make_mut(&mut self.depth);
                depth.update_with_qty_norm(&diff, min_ticksize, qty_norm);
            }
        }
    }
}
