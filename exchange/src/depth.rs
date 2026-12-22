use crate::{
    MinTicksize, Price, PriceStep, UnixMs,
    unit::qty::{Qty, QtyNormalization},
};

use serde::Deserializer;
use serde::de::{Error as SerdeError, IgnoredAny, MapAccess, SeqAccess, Visitor};
use std::fmt;

use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Copy)]
pub struct DeOrder {
    pub price: f64,
    pub qty: f64,
}

/// One price or quantity field: a JSON number or a string-encoded number.
struct OrderNumber(f64);

impl<'de> serde::Deserialize<'de> for OrderNumber {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct OrderNumberVisitor;

        impl Visitor<'_> for OrderNumberVisitor {
            type Value = OrderNumber;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a number or a numeric string")
            }

            fn visit_f64<E: SerdeError>(self, value: f64) -> Result<Self::Value, E> {
                Ok(OrderNumber(value))
            }

            fn visit_i64<E: SerdeError>(self, value: i64) -> Result<Self::Value, E> {
                Ok(OrderNumber(value as f64))
            }

            fn visit_u64<E: SerdeError>(self, value: u64) -> Result<Self::Value, E> {
                Ok(OrderNumber(value as f64))
            }

            fn visit_str<E: SerdeError>(self, value: &str) -> Result<Self::Value, E> {
                value
                    .parse::<f64>()
                    .map(OrderNumber)
                    .map_err(|_| E::custom("invalid numeric string"))
            }
        }

        deserializer.deserialize_any(OrderNumberVisitor)
    }
}

/// Key of an object-encoded depth order: `"0"` is price and `"1"` is quantity.
enum OrderKey {
    Price,
    Qty,
    Other,
}

impl<'de> serde::Deserialize<'de> for OrderKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct OrderKeyVisitor;

        impl Visitor<'_> for OrderKeyVisitor {
            type Value = OrderKey;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an order field key")
            }

            fn visit_str<E: SerdeError>(self, value: &str) -> Result<Self::Value, E> {
                Ok(match value {
                    "0" => OrderKey::Price,
                    "1" => OrderKey::Qty,
                    _ => OrderKey::Other,
                })
            }

            fn visit_u64<E: SerdeError>(self, value: u64) -> Result<Self::Value, E> {
                Ok(match value {
                    0 => OrderKey::Price,
                    1 => OrderKey::Qty,
                    _ => OrderKey::Other,
                })
            }

            fn visit_i64<E: SerdeError>(self, value: i64) -> Result<Self::Value, E> {
                Ok(match value {
                    0 => OrderKey::Price,
                    1 => OrderKey::Qty,
                    _ => OrderKey::Other,
                })
            }
        }

        deserializer.deserialize_any(OrderKeyVisitor)
    }
}

impl<'de> serde::Deserialize<'de> for DeOrder {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct DeOrderVisitor;

        impl<'de> Visitor<'de> for DeOrderVisitor {
            type Value = DeOrder;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a [price, qty] array or a {\"0\": price, \"1\": qty} object")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let price = match seq.next_element::<OrderNumber>() {
                    Ok(Some(OrderNumber(value))) => value,
                    Ok(None) | Err(_) => {
                        return Err(SerdeError::custom("Order price not found or invalid"));
                    }
                };
                let qty = match seq.next_element::<OrderNumber>() {
                    Ok(Some(OrderNumber(value))) => value,
                    Ok(None) | Err(_) => {
                        return Err(SerdeError::custom("Order qty not found or invalid"));
                    }
                };
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(DeOrder { price, qty })
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut price = None;
                let mut qty = None;

                while let Some(key) = map.next_key::<OrderKey>()? {
                    match key {
                        OrderKey::Price => {
                            price = match map.next_value::<OrderNumber>() {
                                Ok(OrderNumber(value)) => Some(value),
                                Err(_) => {
                                    return Err(SerdeError::custom(
                                        "Order price not found or invalid",
                                    ));
                                }
                            };
                        }
                        OrderKey::Qty => {
                            qty = match map.next_value::<OrderNumber>() {
                                Ok(OrderNumber(value)) => Some(value),
                                Err(_) => {
                                    return Err(SerdeError::custom(
                                        "Order qty not found or invalid",
                                    ));
                                }
                            };
                        }
                        OrderKey::Other => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }

                let price =
                    price.ok_or_else(|| SerdeError::custom("Order price not found or invalid"))?;
                let qty =
                    qty.ok_or_else(|| SerdeError::custom("Order qty not found or invalid"))?;
                Ok(DeOrder { price, qty })
            }
        }

        deserializer.deserialize_any(DeOrderVisitor)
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
        let step = PriceStep {
            units: Price::min_tick_units(min_ticksize),
        };
        Self::diff_price_levels(&mut self.bids, &diff.bids, step, qty_norm);
        Self::diff_price_levels(&mut self.asks, &diff.asks, step, qty_norm);
    }

    fn diff_price_levels(
        price_map: &mut BTreeMap<Price, Qty>,
        orders: &[DeOrder],
        step: PriceStep,
        qty_norm: Option<QtyNormalization>,
    ) {
        #[inline]
        fn apply_level(price_map: &mut BTreeMap<Price, Qty>, price: Price, qty: Qty) {
            if qty.is_zero() {
                price_map.remove(&price);
            } else {
                price_map.insert(price, qty);
            }
        }

        match qty_norm {
            Some(normalizer) => {
                for order in orders {
                    let price = Price::from_f64(order.price).round_to_step(step);
                    let qty = Qty::from_f64(normalizer.normalize(order.qty, order.price));
                    apply_level(price_map, price, qty);
                }
            }
            None => {
                for order in orders {
                    let price = Price::from_f64(order.price).round_to_step(step);
                    let qty = Qty::from_f64(order.qty);
                    apply_level(price_map, price, qty);
                }
            }
        }
    }

    fn snapshot_levels(
        orders: &[DeOrder],
        step: PriceStep,
        qty_norm: Option<QtyNormalization>,
    ) -> BTreeMap<Price, Qty> {
        match qty_norm {
            Some(normalizer) => orders
                .iter()
                .map(|order| {
                    (
                        Price::from_f64(order.price).round_to_step(step),
                        Qty::from_f64(normalizer.normalize(order.qty, order.price)),
                    )
                })
                .collect(),
            None => orders
                .iter()
                .map(|order| {
                    (
                        Price::from_f64(order.price).round_to_step(step),
                        Qty::from_f64(order.qty),
                    )
                })
                .collect(),
        }
    }

    fn replace_all_with_qty_norm(
        &mut self,
        snapshot: &DepthPayload,
        min_ticksize: MinTicksize,
        qty_norm: Option<QtyNormalization>,
    ) {
        let step = PriceStep {
            units: Price::min_tick_units(min_ticksize),
        };
        self.bids = Self::snapshot_levels(&snapshot.bids, step, qty_norm);
        self.asks = Self::snapshot_levels(&snapshot.asks, step, qty_norm);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_parsers_agree(json: &str, expected: &[(f64, f64)]) {
        let serde_orders: Vec<DeOrder> = serde_json::from_str(json).unwrap();
        let sonic_orders: Vec<DeOrder> = sonic_rs::from_str(json).unwrap();
        for orders in [&serde_orders, &sonic_orders] {
            assert_eq!(orders.len(), expected.len());
            for (order, (price, qty)) in orders.iter().zip(expected) {
                assert_eq!(order.price, *price);
                assert_eq!(order.qty, *qty);
            }
        }
    }

    #[test]
    fn de_order_parses_string_and_numeric_arrays() {
        assert_parsers_agree(
            r#"[["100.5","2.25"],["99.75","1.5"]]"#,
            &[(100.5, 2.25), (99.75, 1.5)],
        );
        assert_parsers_agree("[[100.5,2.25],[99.75,1.5]]", &[(100.5, 2.25), (99.75, 1.5)]);
    }

    #[test]
    fn de_order_ignores_extra_array_elements() {
        assert_parsers_agree(r#"[["100.5","2.25","ignored",42]]"#, &[(100.5, 2.25)]);
    }

    #[test]
    fn de_order_parses_objects_with_extra_keys() {
        assert_parsers_agree(
            r#"[{"0":"100.5","1":"2.25","2":"ignored"}]"#,
            &[(100.5, 2.25)],
        );
        assert_parsers_agree(r#"[{"0":100.5,"1":2.25}]"#, &[(100.5, 2.25)]);
    }

    #[test]
    fn de_order_last_duplicate_object_key_wins() {
        let orders: Vec<DeOrder> =
            serde_json::from_str(r#"[{"0":"1.5","0":"2.5","1":"3.25"}]"#).unwrap();
        assert_eq!(orders.len(), 1);
        assert_eq!(orders[0].price, 2.5);
        assert_eq!(orders[0].qty, 3.25);
    }

    #[test]
    fn de_order_reports_missing_or_invalid_fields() {
        let error = |json: &str| {
            serde_json::from_str::<DeOrder>(json)
                .err()
                .expect("invalid order must fail")
                .to_string()
        };
        assert!(error(r#"["bad","1.0"]"#).contains("Order price not found or invalid"));
        assert!(error(r#"["1.0"]"#).contains("Order qty not found or invalid"));
        assert!(error(r#"["1.0","bad"]"#).contains("Order qty not found or invalid"));
        assert!(error("{}").contains("Order price not found or invalid"));
        assert!(error(r#"{"1":"2.0"}"#).contains("Order price not found or invalid"));
        assert!(error(r#"{"0":"1.0"}"#).contains("Order qty not found or invalid"));
        assert!(error(r#"{"0":"bad","1":"2.0"}"#).contains("Order price not found or invalid"));
    }
}
