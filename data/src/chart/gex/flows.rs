use exchange::UnixMs;
use exchange::options::derive::{DeriveMakerSide, DeriveMakerTrade};
use exchange::options::{
    OptionContractMatchKey, RawOptionChainSnapshot, RawOptionContractSnapshot,
};
use rustc_hash::{FxHashMap, FxHashSet};

use super::calc::{
    absolute_gamma_per_contract_1pct, current_contract_gamma, current_contract_gex,
    select_contracts,
};
use super::config::{Config, GexExpiryFilter, GexGammaSource};
use super::types::{
    DeriveMakerGammaFlow, FlowQuality, MakerGammaFlowWindow, ObservedGammaDirection,
};

pub fn calculate_derive_maker_gamma_flow(
    chain: &RawOptionChainSnapshot,
    trades: &[DeriveMakerTrade],
    config: &Config,
    observed_at: UnixMs,
) -> DeriveMakerGammaFlow {
    // Observed Derive flow is venue-independent evidence and must not disappear when the
    // Deribit visualization changes its expiry or minimum-OI filters. Matching still remains
    // exact, but it is performed against the complete non-expired Deribit chain.
    let selected = select_contracts(chain, GexExpiryFilter::All, 0.0, observed_at);
    let mut contracts: FxHashMap<OptionContractMatchKey, Vec<&RawOptionContractSnapshot>> =
        FxHashMap::default();
    let mut total_absolute_gex = 0.0;
    for contract in selected {
        let Some(key) = OptionContractMatchKey::new(
            chain.underlying,
            contract.instrument.expiration_timestamp,
            contract.instrument.strike,
            contract.instrument.right,
        ) else {
            continue;
        };
        if let Some((gex, _)) = current_contract_gex(
            contract,
            chain.source_spot,
            observed_at,
            config.gamma_source,
        ) {
            total_absolute_gex += gex;
        }
        contracts.entry(key).or_default().push(contract);
    }
    let calculate = |minutes| {
        calculate_flow_window(
            minutes,
            trades,
            &contracts,
            chain.source_spot,
            total_absolute_gex,
            config.gamma_source,
            observed_at,
        )
    };
    let comparison_selected = select_contracts(
        chain,
        config.expiry_filter,
        config.min_open_interest,
        observed_at,
    );
    let mut comparison_contracts: FxHashMap<
        OptionContractMatchKey,
        Vec<&RawOptionContractSnapshot>,
    > = FxHashMap::default();
    let mut comparison_absolute_gex = 0.0;
    for contract in comparison_selected {
        let Some(key) = OptionContractMatchKey::new(
            chain.underlying,
            contract.instrument.expiration_timestamp,
            contract.instrument.strike,
            contract.instrument.right,
        ) else {
            continue;
        };
        let Some((gex, _)) = current_contract_gex(
            contract,
            chain.source_spot,
            observed_at,
            config.gamma_source,
        ) else {
            continue;
        };
        if gex < config.min_absolute_gex {
            continue;
        }
        comparison_absolute_gex += gex;
        comparison_contracts.entry(key).or_default().push(contract);
    }
    DeriveMakerGammaFlow {
        observed_at,
        five_minutes: calculate(5),
        thirty_minutes: calculate(30),
        two_hours: calculate(120),
        oi_proxy_comparison_30m: calculate_flow_window(
            30,
            trades,
            &comparison_contracts,
            chain.source_spot,
            comparison_absolute_gex,
            config.gamma_source,
            observed_at,
        ),
    }
}

fn calculate_flow_window(
    lookback_minutes: u16,
    trades: &[DeriveMakerTrade],
    contracts: &FxHashMap<OptionContractMatchKey, Vec<&RawOptionContractSnapshot>>,
    spot: f64,
    total_absolute_gex: f64,
    gamma_source: GexGammaSource,
    observed_at: UnixMs,
) -> MakerGammaFlowWindow {
    const MAX_EXPIRY_DIFFERENCE_MS: u64 = 12 * 60 * 60 * 1_000;
    let cutoff = observed_at.saturating_sub(u64::from(lookback_minutes) * 60 * 1_000);
    let mut signed = 0.0;
    let mut gross = 0.0;
    let mut trade_count = 0usize;
    let mut matched_contracts = FxHashSet::default();
    for trade in trades
        .iter()
        .filter(|trade| trade.timestamp >= cutoff && trade.timestamp <= observed_at)
    {
        let Some(candidates) = contracts.get(&trade.key) else {
            continue;
        };
        let Some(contract) = candidates
            .iter()
            .copied()
            .filter(|contract| {
                contract
                    .instrument
                    .expiration_timestamp
                    .as_u64()
                    .abs_diff(trade.expiration_timestamp.as_u64())
                    <= MAX_EXPIRY_DIFFERENCE_MS
            })
            .min_by_key(|contract| {
                contract
                    .instrument
                    .expiration_timestamp
                    .as_u64()
                    .abs_diff(trade.expiration_timestamp.as_u64())
            })
        else {
            continue;
        };
        let gamma = current_contract_gamma(contract, spot, observed_at, gamma_source);
        let Some(per_contract) = gamma.and_then(|gamma| {
            absolute_gamma_per_contract_1pct(gamma, contract.instrument.contract_size, spot)
        }) else {
            continue;
        };
        let trade_gamma = per_contract * trade.amount;
        if !trade_gamma.is_finite() {
            continue;
        }
        signed += match trade.side {
            DeriveMakerSide::Buy => trade_gamma,
            DeriveMakerSide::Sell => -trade_gamma,
        };
        gross += trade_gamma.abs();
        trade_count += 1;
        matched_contracts.insert(contract.instrument.instrument_name.as_str());
    }
    let matched_gex = contracts
        .values()
        .flatten()
        .filter(|contract| matched_contracts.contains(contract.instrument.instrument_name.as_str()))
        .filter_map(|contract| {
            current_contract_gex(contract, spot, observed_at, gamma_source).map(|value| value.0)
        })
        .sum::<f64>();
    let matched_share = if total_absolute_gex > 0.0 {
        (matched_gex / total_absolute_gex).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let imbalance = if gross > 0.0 { signed / gross } else { 0.0 };
    let direction = if gross == 0.0 {
        ObservedGammaDirection::Unavailable
    } else if imbalance >= 0.20 {
        ObservedGammaDirection::LongGamma
    } else if imbalance <= -0.20 {
        ObservedGammaDirection::ShortGamma
    } else {
        ObservedGammaDirection::Balanced
    };
    let quality = if trade_count >= 5 && matched_share >= 0.10 && imbalance.abs() >= 0.35 {
        FlowQuality::High
    } else if trade_count >= 3 && matched_share >= 0.03 && imbalance.abs() >= 0.20 {
        FlowQuality::Medium
    } else {
        FlowQuality::Low
    };
    MakerGammaFlowWindow {
        lookback_minutes,
        signed_gamma_flow_1pct: signed,
        gross_gamma_flow_1pct: gross,
        imbalance,
        matched_deribit_gex_share: matched_share,
        trade_count,
        direction,
        quality,
    }
}
