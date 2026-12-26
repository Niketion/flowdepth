use data::chart::gex::GexExpiryFilter;
use exchange::{
    UnixMs,
    options::{
        GexSource, OptionInstrument, OptionsProvider, OptionsUnderlying, RawOptionChainSnapshot,
        deribit::{DeribitError, DeribitOptionsClient},
        derive::{DeriveMakerTrade, DeriveOptionInstrument, DeriveOptionsClient},
        gex_monitor::{GexMonitorClient, GexProxyHistoryResponse},
        quantwheel::{
            QuantWheelExpirySelection, QuantWheelGexClient, QuantWheelGexSnapshot, QuantWheelQuota,
        },
    },
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const INSTRUMENT_TTL_MS: u64 = 10 * 60 * 1_000;
pub const MARKET_SNAPSHOT_TTL_MS: u64 = 15 * 1_000;
pub const FRESH_THRESHOLD_MS: u64 = 45 * 1_000;
pub const EXPIRED_THRESHOLD_MS: u64 = 5 * 60 * 1_000;
pub const PROXY_REFRESH_MS: u64 = 5 * 60 * 1_000;
pub const QUANTWHEEL_REFRESH_MS: u64 = 5 * 60 * 1_000;
pub const DERIVE_INSTRUMENT_REFRESH_MS: u64 = 10 * 60 * 1_000;
pub const DERIVE_TRADE_REFRESH_MS: u64 = 5 * 1_000;
pub const DERIVE_INITIAL_BACKFILL_MS: u64 = 2 * 60 * 60 * 1_000;

#[derive(Debug, Clone)]
pub struct QuantWheelFetchCompletion {
    pub underlying: OptionsUnderlying,
    pub expiry_filter: GexExpiryFilter,
    pub epoch: u64,
    pub expiration_count: usize,
    pub resolved_expirations: Arc<[String]>,
    pub result: Result<QuantWheelGexSnapshot, Arc<str>>,
    pub quota: Option<QuantWheelQuota>,
    pub rate_limited: bool,
}

#[derive(Debug, Clone)]
pub struct GexProxyFetchCompletion {
    pub underlying: OptionsUnderlying,
    pub epoch: u64,
    pub result: Result<GexProxyHistoryResponse, Arc<str>>,
}

#[derive(Debug, Clone, Copy)]
pub struct GexConsumer {
    pub source: GexSource,
    pub expiry_filter: GexExpiryFilter,
}

impl From<GexSource> for GexConsumer {
    fn from(source: GexSource) -> Self {
        Self {
            source,
            expiry_filter: GexExpiryFilter::SevenDays,
        }
    }
}

impl From<OptionsUnderlying> for GexConsumer {
    fn from(underlying: OptionsUnderlying) -> Self {
        GexSource::from(underlying).into()
    }
}

impl From<(GexSource, GexExpiryFilter)> for GexConsumer {
    fn from((source, expiry_filter): (GexSource, GexExpiryFilter)) -> Self {
        Self {
            source,
            expiry_filter,
        }
    }
}
pub const DERIVE_FETCH_OVERLAP_MS: u64 = 10 * 1_000;
pub const DERIVE_RETENTION_MS: u64 = 24 * 60 * 60 * 1_000;

pub(super) fn expiry_filter_days(filter: GexExpiryFilter) -> u16 {
    match filter {
        GexExpiryFilter::NextExpiry => 0,
        GexExpiryFilter::OneDay => 1,
        GexExpiryFilter::TwoDays => 2,
        GexExpiryFilter::ThreeDays => 3,
        GexExpiryFilter::SevenDays => 7,
        GexExpiryFilter::ThirtyDays => 30,
        GexExpiryFilter::All => u16::MAX,
    }
}

fn quantwheel_expiry_selection(filter: GexExpiryFilter) -> QuantWheelExpirySelection {
    match filter {
        GexExpiryFilter::NextExpiry => QuantWheelExpirySelection::NextExpiry,
        GexExpiryFilter::All => QuantWheelExpirySelection::All,
        filter => QuantWheelExpirySelection::ThroughDays(expiry_filter_days(filter)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub struct OptionsChainKey {
    pub provider: OptionsProvider,
    pub underlying: OptionsUnderlying,
}

impl OptionsChainKey {
    pub const fn deribit(underlying: OptionsUnderlying) -> Self {
        Self {
            provider: OptionsProvider::Deribit,
            underlying,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GexFetchKind {
    Instruments(OptionsChainKey),
    Snapshot(OptionsChainKey),
}

impl GexFetchKind {
    pub const fn key(self) -> OptionsChainKey {
        match self {
            Self::Instruments(key) | Self::Snapshot(key) => key,
        }
    }
}

#[derive(Debug, Clone)]
pub enum GexFetchResult {
    Instruments {
        key: OptionsChainKey,
        epoch: u64,
        result: Result<Vec<OptionInstrument>, Arc<str>>,
    },
    Snapshot {
        key: OptionsChainKey,
        epoch: u64,
        result: Result<RawOptionChainSnapshot, Arc<str>>,
    },
}

impl GexFetchResult {
    pub fn epoch(&self) -> u64 {
        match self {
            Self::Instruments { epoch, .. } | Self::Snapshot { epoch, .. } => *epoch,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DeriveInstrumentsFetchResult {
    pub underlying: OptionsUnderlying,
    pub epoch: u64,
    pub result: Result<Vec<DeriveOptionInstrument>, Arc<str>>,
}

#[derive(Debug, Clone)]
pub struct DeriveTradesFetchResult {
    pub underlying: OptionsUnderlying,
    pub epoch: u64,
    pub result: Result<Vec<DeriveMakerTrade>, Arc<str>>,
}

#[derive(Debug, Clone, Copy)]
pub struct DeriveTradeFetchRequest {
    pub underlying: OptionsUnderlying,
    pub from: UnixMs,
    pub to: UnixMs,
}

pub async fn execute_fetch(
    client: DeribitOptionsClient,
    request: GexFetchKind,
    instruments: Arc<[OptionInstrument]>,
    epoch: u64,
) -> GexFetchResult {
    let key = request.key();
    match request {
        GexFetchKind::Instruments(_) => GexFetchResult::Instruments {
            key,
            epoch,
            result: client
                .fetch_instruments(key.underlying)
                .await
                .map_err(error_text),
        },
        GexFetchKind::Snapshot(_) => GexFetchResult::Snapshot {
            key,
            epoch,
            result: client
                .fetch_chain(key.underlying, &instruments)
                .await
                .map_err(error_text),
        },
    }
}

pub async fn execute_proxy_fetch(
    client: GexMonitorClient,
    underlying: OptionsUnderlying,
    epoch: u64,
) -> GexProxyFetchCompletion {
    let result = client
        .fetch_history(underlying)
        .await
        .map_err(|error| Arc::from(error.to_string()));
    GexProxyFetchCompletion {
        underlying,
        epoch,
        result,
    }
}

pub async fn execute_quantwheel_fetch(
    client: QuantWheelGexClient,
    underlying: OptionsUnderlying,
    expiry_filter: GexExpiryFilter,
    epoch: u64,
) -> QuantWheelFetchCompletion {
    match client
        .fetch_gex(underlying, quantwheel_expiry_selection(expiry_filter))
        .await
    {
        Ok(response) => QuantWheelFetchCompletion {
            underlying,
            expiry_filter,
            epoch,
            expiration_count: response.expirations.len(),
            resolved_expirations: response
                .expirations
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .into(),
            result: Ok(response.snapshot),
            quota: Some(response.quota),
            rate_limited: false,
        },
        Err(error) => QuantWheelFetchCompletion {
            underlying,
            expiry_filter,
            epoch,
            expiration_count: 0,
            resolved_expirations: Arc::from([]),
            quota: error.quota(),
            rate_limited: error.is_rate_limited(),
            result: Err(Arc::from(error.to_string())),
        },
    }
}

pub async fn execute_derive_instruments_fetch(
    client: DeriveOptionsClient,
    underlying: OptionsUnderlying,
    epoch: u64,
) -> DeriveInstrumentsFetchResult {
    DeriveInstrumentsFetchResult {
        underlying,
        epoch,
        result: client
            .fetch_instruments(underlying)
            .await
            .map_err(|error| Arc::from(error.to_string())),
    }
}

pub async fn execute_derive_trades_fetch(
    client: DeriveOptionsClient,
    request: DeriveTradeFetchRequest,
    instruments: Arc<[DeriveOptionInstrument]>,
    epoch: u64,
) -> DeriveTradesFetchResult {
    DeriveTradesFetchResult {
        underlying: request.underlying,
        epoch,
        result: client
            .fetch_trade_history(request.underlying, request.from, request.to, &instruments)
            .await
            .map_err(|error| Arc::from(error.to_string())),
    }
}

fn error_text(error: DeribitError) -> Arc<str> {
    Arc::from(error.to_string())
}
