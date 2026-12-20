use std::time::{Duration, Instant};

use exchange::{PushFrequency, Ticker, TickerInfo, Timeframe, adapter::StreamKind};
use serde::{Deserialize, Serialize};

/// Persisted stream resolution retry interval.
const RESOLVE_RETRY_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq)]
pub enum ResolvedStream {
    /// Streams that are persisted but need to be resolved for use.
    Waiting {
        streams: Vec<PersistStreamKind>,
        last_attempt: Option<Instant>,
    },
    /// Streams that are active and ready to use, but cannot persist.
    Ready(Vec<StreamKind>),
    /// A tape with an active primary and secondary tickers awaiting metadata.
    PartiallyReady {
        ready: Vec<StreamKind>,
        configured: Vec<PersistStreamKind>,
        last_attempt: Option<Instant>,
    },
    Blocked {
        streams: Vec<PersistStreamKind>,
        reason: String,
        last_attempt: Option<Instant>,
    },
}

impl ResolvedStream {
    pub fn waiting(streams: Vec<PersistStreamKind>) -> Self {
        ResolvedStream::Waiting {
            streams,
            last_attempt: None,
        }
    }

    /// Returns streams to resolve only if the retry interval has elapsed.
    pub fn due_streams_to_resolve(&mut self, now: Instant) -> Option<Vec<PersistStreamKind>> {
        let (streams, last_attempt) = match self {
            ResolvedStream::Waiting {
                streams,
                last_attempt,
            } => (streams, last_attempt),
            ResolvedStream::Blocked {
                streams,
                last_attempt,
                ..
            }
            | ResolvedStream::PartiallyReady {
                configured: streams,
                last_attempt,
                ..
            } => (streams, last_attempt),
            _ => return None,
        };

        if streams.is_empty() {
            return None;
        }

        let should_retry = last_attempt
            .map(|t| now.duration_since(t) >= RESOLVE_RETRY_INTERVAL)
            .unwrap_or(true);

        if !should_retry {
            return None;
        }

        *last_attempt = Some(now);
        Some(streams.clone())
    }

    pub fn matches_stream(&self, stream: &StreamKind) -> bool {
        self.ready_iter().is_some_and(|mut existing| {
            existing.any(|candidate| {
                match (candidate.as_trade_stream(), stream.as_trade_stream()) {
                    (Some(a), Some(b)) => a.ticker == b.ticker,
                    _ => candidate == stream,
                }
            })
        })
    }

    pub fn ready_iter_mut(&mut self) -> Option<impl Iterator<Item = &mut StreamKind>> {
        match self {
            ResolvedStream::Ready(streams)
            | ResolvedStream::PartiallyReady { ready: streams, .. } => Some(streams.iter_mut()),
            _ => None,
        }
    }

    pub fn ready_iter(&self) -> Option<impl Iterator<Item = &StreamKind>> {
        match self {
            ResolvedStream::Ready(streams)
            | ResolvedStream::PartiallyReady { ready: streams, .. } => Some(streams.iter()),
            _ => None,
        }
    }

    pub fn find_ready_map<F, T>(&self, f: F) -> Option<T>
    where
        F: FnMut(&StreamKind) -> Option<T>,
    {
        self.ready_iter()?.find_map(f)
    }

    pub fn into_waiting(self) -> Vec<PersistStreamKind> {
        match self {
            ResolvedStream::Waiting { streams, .. } => streams,
            ResolvedStream::Ready(streams) => {
                streams.into_iter().map(PersistStreamKind::from).collect()
            }
            ResolvedStream::Blocked { streams, .. } => streams,
            ResolvedStream::PartiallyReady { configured, .. } => configured,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub enum PersistStreamKind {
    Kline {
        ticker: Ticker,
        timeframe: Timeframe,
    },
    Depth(PersistDepth),
    Trades {
        ticker: Ticker,
    },
    /// Deprecated combined stream, kept for backward compatibility.
    /// Will be converted to separate Depth and Trades on load.
    DepthAndTrades(PersistDepth),
}

impl PersistStreamKind {
    pub fn ticker(&self) -> Ticker {
        match self {
            Self::Kline { ticker, .. } | Self::Trades { ticker } => *ticker,
            Self::Depth(depth) | Self::DepthAndTrades(depth) => depth.ticker,
        }
    }

    pub fn exchange(&self) -> exchange::adapter::Exchange {
        self.ticker().exchange
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct PersistDepth {
    pub ticker: Ticker,
    #[serde(default = "default_depth_aggr")]
    pub depth_aggr: exchange::adapter::StreamTicksize,
    #[serde(default = "default_push_freq")]
    pub push_freq: PushFrequency,
}

impl From<StreamKind> for PersistStreamKind {
    fn from(stream: StreamKind) -> Self {
        match stream {
            StreamKind::Kline {
                ticker_info,
                timeframe,
            } => PersistStreamKind::Kline {
                ticker: ticker_info.ticker,
                timeframe,
            },
            StreamKind::Depth {
                ticker_info,
                depth_aggr,
                push_freq,
            } => PersistStreamKind::Depth(PersistDepth {
                ticker: ticker_info.ticker,
                depth_aggr,
                push_freq,
            }),
            StreamKind::Trades { ticker_info } => PersistStreamKind::Trades {
                ticker: ticker_info.ticker,
            },
        }
    }
}

impl PersistStreamKind {
    /// Try to convert into runtime StreamKind list. `resolver` should return Some(TickerInfo) for a ticker,
    /// otherwise the conversion fails (so caller can trigger a refresh / fetch).
    pub fn into_stream_kinds<F>(self, mut resolver: F) -> Result<Vec<StreamKind>, String>
    where
        F: FnMut(&Ticker) -> Option<TickerInfo>,
    {
        match self {
            PersistStreamKind::Kline { ticker, timeframe } => resolver(&ticker)
                .map(|ti| {
                    vec![StreamKind::Kline {
                        ticker_info: ti,
                        timeframe,
                    }]
                })
                .ok_or_else(|| format!("Ticker metadata not found for {}", ticker)),
            PersistStreamKind::Depth(d) => resolver(&d.ticker)
                .map(|ti| {
                    vec![StreamKind::Depth {
                        ticker_info: ti,
                        depth_aggr: d.depth_aggr,
                        push_freq: d.push_freq,
                    }]
                })
                .ok_or_else(|| format!("Ticker metadata not found for {}", d.ticker)),
            PersistStreamKind::Trades { ticker } => resolver(&ticker)
                .map(|ti| vec![StreamKind::Trades { ticker_info: ti }])
                .ok_or_else(|| format!("Ticker metadata not found for {}", ticker)),
            PersistStreamKind::DepthAndTrades(d) => resolver(&d.ticker)
                .map(|ti| {
                    vec![
                        StreamKind::Depth {
                            ticker_info: ti,
                            depth_aggr: d.depth_aggr,
                            push_freq: d.push_freq,
                        },
                        StreamKind::Trades { ticker_info: ti },
                    ]
                })
                .ok_or_else(|| format!("Ticker metadata not found for {}", d.ticker)),
        }
    }
}

fn default_depth_aggr() -> exchange::adapter::StreamTicksize {
    exchange::adapter::StreamTicksize::Client
}

fn default_push_freq() -> PushFrequency {
    PushFrequency::ServerDefault
}

#[cfg(test)]
mod tests {
    use super::*;
    use exchange::adapter::Exchange;

    #[test]
    fn trade_routing_matches_market_across_metadata_versions() {
        let ticker = Ticker::new("BTCUSDT", Exchange::BinanceLinear);
        let original = TickerInfo::new(ticker, 0.01, 0.001, None);
        let updated = TickerInfo::new(ticker, 0.1, 0.001, None);
        let other = TickerInfo::new(
            Ticker::new("BTCUSDT", Exchange::BybitLinear),
            0.1,
            0.001,
            None,
        );
        let selected = ResolvedStream::Ready(vec![StreamKind::Trades {
            ticker_info: original,
        }]);
        assert!(selected.matches_stream(&StreamKind::Trades {
            ticker_info: updated
        }));
        assert!(!selected.matches_stream(&StreamKind::Trades { ticker_info: other }));
    }
}
