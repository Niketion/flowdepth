use super::super::event_queue::{
    CriticalSendOutcome, EVENT_QUEUE_CAPACITY, EVENT_QUEUE_OVERFLOW_REASON, EventQueueStats,
    MAX_DISCONNECT_REASON_CHARS, MAX_QUEUED_BOOK_DELTA_LEVELS, MAX_QUEUED_ORDERFLOW_TRADES,
    MAX_QUEUED_TRADES, SendOutcome, event_channel, event_channel_with_capacity,
};
use super::super::raw_queue::{
    RAW_FRAME_BACKPRESSURE_ERROR, RAW_FRAME_QUEUE_BYTE_CAPACITY, RAW_FRAME_QUEUE_CAPACITY,
    RawFrameSender, RawTrySend, raw_frame_channel,
};
use super::super::transport::WsConnection;
use super::super::*;
use super::test_support::*;
use crate::adapter::DepthDiscontinuityReason;
use crate::depth::Depth;
use crate::orderflow::{
    BookLevelDelta, NormalizedTradeEvent, OrderFlowDataQuality, OrderFlowEvent,
};
use crate::unit::{Price, Qty};
use fastwebsockets::{FragmentCollectorRead, Frame, OpCode, Payload, WebSocketWrite};
use futures::StreamExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::AsyncReadExt;

fn depth_event(stream: StreamKind, time_ms: u64, depth: &Arc<Depth>) -> Event {
    Event::DepthReceived(stream, UnixMs::new(time_ms), Arc::clone(depth))
}

fn trades_event(stream: StreamKind, update_ms: u64, trades: Vec<Trade>) -> Event {
    Event::TradesReceived(stream, UnixMs::new(update_ms), trades.into_boxed_slice())
}

fn orderflow_trade_ids(trades: &[NormalizedTradeEvent]) -> Vec<u64> {
    trades.iter().map(|trade| trade.trade_id).collect()
}

#[test]
fn control_events_are_never_dropped_and_preserve_session_boundaries() {
    let capacity = 9;
    let (mut tx, mut rx) = event_channel_with_capacity(capacity);
    let ti_a = ticker_info("AAAUSDT");
    let ti_b = ticker_info("BBBUSDT");
    let stream_a = depth_stream(ti_a);
    let stream_b = depth_stream(ti_b);
    let pre = depth_with_bid(100.0);
    assert_eq!(
        tx.send(depth_event(stream_a, 1, &pre)),
        SendOutcome::Delivered
    );
    assert_eq!(
        tx.send(Event::Connected(Arc::from(vec![stream_a]))),
        SendOutcome::Delivered
    );
    let post = depth_with_bid(101.0);
    assert_eq!(
        tx.send(depth_event(stream_a, 2, &post)),
        SendOutcome::Delivered
    );
    for i in 0..3 {
        let ti = ticker_info(&format!("FILL{i}USDT"));
        let stream = depth_stream(ti);
        let fill = depth_with_bid(50.0);
        assert_eq!(
            tx.send(depth_event(stream, 3, &fill)),
            SendOutcome::Delivered
        );
    }
    assert_eq!(
        tx.send(Event::Disconnected(
            Arc::from(vec![stream_a]),
            "boundary".to_string(),
        )),
        SendOutcome::Delivered
    );
    assert!(tx.stats().high_water_mark <= capacity);

    // The queue fills while alternating control events compact repeated
    // empty flaps instead of growing past the slot capacity.
    let stream_b_scope: Arc<[StreamKind]> = Arc::from(vec![stream_b]);
    for i in 0..20 {
        let outcome = if i % 2 == 0 {
            tx.send(Event::Connected(Arc::clone(&stream_b_scope)))
        } else {
            tx.send(Event::Disconnected(
                Arc::clone(&stream_b_scope),
                format!("burst-{i}"),
            ))
        };
        assert_eq!(outcome, SendOutcome::Delivered);
        assert!(tx.stats().high_water_mark <= capacity);
    }
    assert_eq!(tx.stats().high_water_mark, capacity);

    let events = drain_events(&mut rx);
    assert_eq!(events.len(), capacity - 1);
    assert!(matches!(
        &events[0],
        Event::DepthReceived(stream, time, depth)
            if *stream == stream_a
                && *time == UnixMs::new(1)
                && depth_price(depth) == 100.0
    ));
    assert!(matches!(
        &events[1],
        Event::Connected(streams) if streams.len() == 1 && streams[0] == stream_a
    ));
    assert!(matches!(
        &events[2],
        Event::DepthReceived(stream, time, depth)
            if *stream == stream_a
                && *time == UnixMs::new(2)
                && depth_price(depth) == 101.0
    ));
    for event in &events[3..6] {
        assert!(matches!(
            event,
            Event::DepthReceived(_, time, _) if *time == UnixMs::new(3)
        ));
    }
    assert!(matches!(
        &events[6],
        Event::Disconnected(streams, reason)
            if streams.len() == 1 && streams[0] == stream_a && reason == "boundary"
    ));
    assert!(matches!(
        &events[7],
        Event::Disconnected(streams, reason)
            if streams.len() == 1 && streams[0] == stream_b && reason == "burst-19"
    ));
}

#[test]
fn depth_received_coalesces_per_stream_within_segment_only() {
    let (mut tx, mut rx) = event_channel_with_capacity(8);
    let stream_a = depth_stream(ticker_info("AAAUSDT"));
    let stream_b = depth_stream(ticker_info("BBBUSDT"));
    let a1 = depth_with_bid(100.0);
    let a2 = depth_with_bid(101.0);
    let a3 = depth_with_bid(102.0);
    let a4 = depth_with_bid(103.0);
    let b1 = depth_with_bid(200.0);

    assert_eq!(
        tx.send(depth_event(stream_a, 1, &a1)),
        SendOutcome::Delivered
    );
    assert_eq!(
        tx.send(depth_event(stream_b, 1, &b1)),
        SendOutcome::Delivered
    );
    assert_eq!(
        tx.send(depth_event(stream_a, 2, &a2)),
        SendOutcome::Coalesced
    );
    assert_eq!(tx.stats().coalesced_depth, 1);
    assert_eq!(
        tx.send(Event::Connected(Arc::from(vec![stream_a]))),
        SendOutcome::Delivered
    );
    // A new depth snapshot after a session boundary must not replace the old one.
    assert_eq!(
        tx.send(depth_event(stream_a, 3, &a3)),
        SendOutcome::Delivered
    );
    assert_eq!(
        tx.send(depth_event(stream_a, 4, &a4)),
        SendOutcome::Coalesced
    );
    assert_eq!(tx.stats().coalesced_depth, 2);

    let events = drain_events(&mut rx);
    assert_eq!(events.len(), 4);
    match &events[0] {
        Event::DepthDiscontinuous {
            stream,
            time,
            depth,
            reason,
        } => {
            assert_eq!(*stream, stream_a);
            assert_eq!(*time, UnixMs::new(2));
            assert!(Arc::ptr_eq(depth, &a2));
            assert_eq!(*reason, DepthDiscontinuityReason::Coalesced);
        }
        other => panic!("unexpected event: {other:?}"),
    }
    match &events[1] {
        Event::DepthReceived(stream, time, depth) => {
            assert_eq!(*stream, stream_b);
            assert_eq!(*time, UnixMs::new(1));
            assert!(Arc::ptr_eq(depth, &b1));
        }
        other => panic!("unexpected event: {other:?}"),
    }
    assert!(matches!(&events[2], Event::Connected(_)));
    match &events[3] {
        Event::DepthDiscontinuous {
            stream,
            time,
            depth,
            reason,
        } => {
            assert_eq!(*stream, stream_a);
            assert_eq!(*time, UnixMs::new(4));
            assert!(Arc::ptr_eq(depth, &a4));
            assert_eq!(*reason, DepthDiscontinuityReason::Coalesced);
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

#[test]
fn depth_discontinuity_coalescing_preserves_resynced_and_bounds_slots() {
    let capacity = 2;
    let (mut tx, mut rx) = event_channel_with_capacity(capacity);
    let stream_a = depth_stream(ticker_info("AAAUSDT"));
    let stream_b = depth_stream(ticker_info("BBBUSDT"));
    let a1 = depth_with_bid(100.0);
    let a2 = depth_with_bid(101.0);
    let a3 = depth_with_bid(102.0);
    let b1 = depth_with_bid(200.0);
    let b2 = depth_with_bid(201.0);

    assert_eq!(
        tx.send(depth_event(stream_a, 1, &a1)),
        SendOutcome::Delivered
    );
    // A resynced discontinuity coalesced onto a plain depth event keeps Resynced.
    assert_eq!(
        tx.send(Event::DepthDiscontinuous {
            stream: stream_a,
            time: UnixMs::new(2),
            depth: Arc::clone(&a2),
            reason: DepthDiscontinuityReason::Resynced,
        }),
        SendOutcome::Coalesced
    );
    // A non-coalesced discontinuity is delivered verbatim with its reason.
    assert_eq!(
        tx.send(Event::DepthDiscontinuous {
            stream: stream_b,
            time: UnixMs::new(1),
            depth: Arc::clone(&b1),
            reason: DepthDiscontinuityReason::Resynced,
        }),
        SendOutcome::Delivered
    );
    // A plain depth event coalesced onto a resynced discontinuity keeps Resynced.
    assert_eq!(
        tx.send(depth_event(stream_b, 2, &b2)),
        SendOutcome::Coalesced
    );
    // Further coalescing keeps Resynced and uses no extra slots.
    assert_eq!(
        tx.send(depth_event(stream_a, 3, &a3)),
        SendOutcome::Coalesced
    );
    assert!(tx.stats().high_water_mark <= capacity);
    assert_eq!(tx.stats().coalesced_depth, 3);

    let events = drain_events(&mut rx);
    assert_eq!(events.len(), 2);
    match &events[0] {
        Event::DepthDiscontinuous {
            stream,
            time,
            depth,
            reason,
        } => {
            assert_eq!(*stream, stream_a);
            assert_eq!(*time, UnixMs::new(3));
            assert!(Arc::ptr_eq(depth, &a3));
            assert_eq!(*reason, DepthDiscontinuityReason::Resynced);
        }
        other => panic!("unexpected event: {other:?}"),
    }
    match &events[1] {
        Event::DepthDiscontinuous {
            stream,
            time,
            depth,
            reason,
        } => {
            assert_eq!(*stream, stream_b);
            assert_eq!(*time, UnixMs::new(2));
            assert!(Arc::ptr_eq(depth, &b2));
            assert_eq!(*reason, DepthDiscontinuityReason::Resynced);
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

#[test]
fn kline_received_coalesces_same_timestamp_only_and_overflows_when_exhausted() {
    let (mut tx, mut rx) = event_channel_with_capacity(3);
    let stream_a = kline_stream(ticker_info("AAAUSDT"));
    let stream_b = kline_stream(ticker_info("BBBUSDT"));

    assert_eq!(
        tx.send(Event::KlineReceived(stream_a, kline(100, 1.0))),
        SendOutcome::Delivered
    );
    assert_eq!(
        tx.send(Event::KlineReceived(stream_a, kline(100, 1.5))),
        SendOutcome::Coalesced
    );
    assert_eq!(
        tx.send(Event::KlineReceived(stream_a, kline(200, 2.0))),
        SendOutcome::Delivered
    );
    assert_eq!(
        tx.send(Event::KlineReceived(stream_b, kline(100, 9.0))),
        SendOutcome::Delivered
    );
    assert_eq!(tx.stats().coalesced_kline, 1);

    // Same (stream, time) still coalesces even when the slot cap is full.
    assert_eq!(
        tx.send(Event::KlineReceived(stream_a, kline(100, 1.6))),
        SendOutcome::Coalesced
    );
    assert_eq!(tx.stats().coalesced_kline, 2);
    // A distinct candle timestamp needs a new slot; the queue is full.
    assert_eq!(
        tx.send(Event::KlineReceived(stream_a, kline(300, 3.0))),
        SendOutcome::Overflow
    );
    assert_eq!(tx.stats().overflow_resyncs, 1);

    let events = drain_events(&mut rx);
    assert_eq!(events.len(), 3);
    match &events[0] {
        Event::KlineReceived(stream, candle) => {
            assert_eq!(*stream, stream_a);
            assert_eq!(candle.time, UnixMs::new(100));
            assert!((candle.close.to_f64() - 1.6).abs() < 1e-9);
        }
        other => panic!("unexpected event: {other:?}"),
    }
    match &events[1] {
        Event::KlineReceived(stream, candle) => {
            assert_eq!(*stream, stream_a);
            assert_eq!(candle.time, UnixMs::new(200));
        }
        other => panic!("unexpected event: {other:?}"),
    }
    match &events[2] {
        Event::KlineReceived(stream, candle) => {
            assert_eq!(*stream, stream_b);
            assert_eq!(candle.time, UnixMs::new(100));
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

#[test]
fn trades_received_merges_in_order_and_overflows_rather_than_dropping() {
    let (mut tx, mut rx) = event_channel_with_capacity(4);
    let stream_a = trades_stream(ticker_info("AAAUSDT"));
    let stream_b = trades_stream(ticker_info("BBBUSDT"));

    assert_eq!(
        tx.send(trades_event(
            stream_a,
            1000,
            vec![trade(1, 1000), trade(2, 1001)]
        )),
        SendOutcome::Delivered
    );
    assert_eq!(
        tx.send(trades_event(stream_b, 1000, vec![trade(10, 900)])),
        SendOutcome::Delivered
    );
    assert_eq!(
        tx.send(trades_event(
            stream_a,
            2000,
            vec![trade(3, 1002), trade(4, 1003)]
        )),
        SendOutcome::Coalesced
    );
    assert_eq!(tx.stats().coalesced_trade_batches, 1);
    assert_eq!(
        tx.send(Event::Connected(Arc::from(vec![stream_a]))),
        SendOutcome::Delivered
    );
    // After a session boundary, trades for the same stream must start a new entry.
    assert_eq!(
        tx.send(trades_event(stream_a, 3000, vec![trade(5, 2000)])),
        SendOutcome::Delivered
    );

    let events = drain_events(&mut rx);
    assert_eq!(events.len(), 4);
    match &events[0] {
        Event::TradesReceived(stream, update_t, trades) => {
            assert_eq!(*stream, stream_a);
            assert_eq!(*update_t, UnixMs::new(2000));
            let ids: Vec<_> = trades.iter().map(|trade| trade.id).collect();
            assert_eq!(ids, vec![Some(1), Some(2), Some(3), Some(4)]);
        }
        other => panic!("unexpected event: {other:?}"),
    }
    match &events[1] {
        Event::TradesReceived(stream, _, trades) => {
            assert_eq!(*stream, stream_b);
            assert_eq!(trades.len(), 1);
            assert_eq!(trades[0].id, Some(10));
        }
        other => panic!("unexpected event: {other:?}"),
    }
    assert!(matches!(&events[2], Event::Connected(_)));
    match &events[3] {
        Event::TradesReceived(stream, update_t, trades) => {
            assert_eq!(*stream, stream_a);
            assert_eq!(*update_t, UnixMs::new(3000));
            assert_eq!(trades.len(), 1);
            assert_eq!(trades[0].id, Some(5));
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

#[test]
fn trades_received_cap_merges_up_to_limit_then_returns_overflow() {
    let (mut tx, mut rx) = event_channel_with_capacity(4);
    let stream = trades_stream(ticker_info("AAAUSDT"));
    let half = MAX_QUEUED_TRADES / 2;
    let first = (0..half as u64).map(|id| trade(id, id)).collect::<Vec<_>>();
    let second = (half as u64..MAX_QUEUED_TRADES as u64)
        .map(|id| trade(id, id))
        .collect::<Vec<_>>();
    assert_eq!(
        tx.send(trades_event(stream, 1, first)),
        SendOutcome::Delivered
    );
    assert_eq!(
        tx.send(trades_event(stream, 2, second)),
        SendOutcome::Coalesced
    );
    let overflow = trades_event(stream, 3, vec![trade(MAX_QUEUED_TRADES as u64, 1)]);
    assert_eq!(tx.send(overflow), SendOutcome::Overflow);
    assert_eq!(tx.stats().overflow_resyncs, 1);

    let events = drain_events(&mut rx);
    assert_eq!(events.len(), 1);
    match &events[0] {
        Event::TradesReceived(_, update_t, trades) => {
            assert_eq!(*update_t, UnixMs::new(2));
            assert_eq!(trades.len(), MAX_QUEUED_TRADES);
            assert_eq!(trades.first().and_then(|t| t.id), Some(0));
            assert_eq!(
                trades.last().and_then(|t| t.id),
                Some(MAX_QUEUED_TRADES as u64 - 1)
            );
        }
        other => panic!("unexpected event: {other:?}"),
    }

    // An oversized first batch must also overflow explicitly, never truncate.
    let (mut tx, mut rx) = event_channel_with_capacity(4);
    let oversized = (0..=MAX_QUEUED_TRADES as u64)
        .map(|id| trade(id, id))
        .collect::<Vec<_>>();
    assert_eq!(
        tx.send(trades_event(stream, 1, oversized)),
        SendOutcome::Overflow
    );
    assert!(drain_events(&mut rx).is_empty());
}

#[test]
fn orderflow_book_delta_overflow_sheds_only_that_ticker_and_emits_gap() {
    let (mut tx, mut rx) = event_channel_with_capacity(3);
    let ti = ticker_info("AAAUSDT");
    let other_ti = ticker_info("BBBUSDT");
    let delta1 = book_delta(ti, 1, 100);
    let delta2 = book_delta(ti, 2, 101);
    let other = book_delta(other_ti, 1, 100);

    assert_eq!(
        tx.send(Event::OrderFlow(OrderFlowEvent::BookDelta(delta1))),
        SendOutcome::Delivered
    );
    assert_eq!(
        tx.send(Event::OrderFlow(OrderFlowEvent::BookDelta(delta2))),
        SendOutcome::Delivered
    );
    assert_eq!(
        tx.send(Event::OrderFlow(OrderFlowEvent::BookDelta(other))),
        SendOutcome::Delivered
    );
    let overflow = book_delta(ti, 3, 250);
    assert_eq!(
        tx.send(Event::OrderFlow(OrderFlowEvent::BookDelta(overflow))),
        SendOutcome::Overflow
    );
    let stats = tx.stats();
    assert_eq!(stats.orderflow_gaps, 1);
    assert_eq!(stats.overflow_resyncs, 1);

    let events = drain_events(&mut rx);
    assert_eq!(events.len(), 2);
    match &events[0] {
        Event::OrderFlow(OrderFlowEvent::BookDelta(delta)) => {
            assert_eq!(delta.ticker_info, other_ti);
        }
        other => panic!("unexpected event: {other:?}"),
    }
    match &events[1] {
        Event::OrderFlow(OrderFlowEvent::Quality {
            ticker_info,
            at,
            quality,
        }) => {
            assert_eq!(*ticker_info, ti);
            assert_eq!(*at, UnixMs::new(250));
            assert_eq!(*quality, OrderFlowDataQuality::Gap);
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

#[test]
fn orderflow_trades_merge_up_to_cap_and_overflow_emits_gap() {
    let (mut tx, mut rx) = event_channel_with_capacity(4);
    let ti = ticker_info("AAAUSDT");
    let half = MAX_QUEUED_ORDERFLOW_TRADES / 2;
    let first: Box<[NormalizedTradeEvent]> = (0..half as u64)
        .map(|id| normalized_trade(ti, id, id))
        .collect::<Vec<_>>()
        .into_boxed_slice();
    let second: Box<[NormalizedTradeEvent]> = (half as u64..MAX_QUEUED_ORDERFLOW_TRADES as u64)
        .map(|id| normalized_trade(ti, id, id))
        .collect::<Vec<_>>()
        .into_boxed_slice();
    assert_eq!(
        tx.send(Event::OrderFlowTrades(first)),
        SendOutcome::Delivered
    );
    assert_eq!(
        tx.send(Event::OrderFlowTrades(second)),
        SendOutcome::Coalesced
    );
    // The queue still holds one merged batch with the full cap.
    assert_eq!(tx.stats().coalesced_trade_batches, 0);
    let overflow = vec![normalized_trade(
        ti,
        MAX_QUEUED_ORDERFLOW_TRADES as u64,
        7777,
    )]
    .into_boxed_slice();
    assert_eq!(
        tx.send(Event::OrderFlowTrades(overflow)),
        SendOutcome::Overflow
    );
    let stats = tx.stats();
    assert_eq!(stats.orderflow_gaps, 1);
    assert_eq!(stats.overflow_resyncs, 1);

    let events = drain_events(&mut rx);
    assert_eq!(events.len(), 1);
    match &events[0] {
        Event::OrderFlow(OrderFlowEvent::Quality {
            ticker_info,
            at,
            quality,
        }) => {
            assert_eq!(*ticker_info, ti);
            assert_eq!(*at, UnixMs::new(7777));
            assert_eq!(*quality, OrderFlowDataQuality::Gap);
        }
        other => panic!("overflow must emit explicit Gap, got {other:?}"),
    }
}

#[test]
fn orderflow_single_trades_merge_with_batches_preserving_order() {
    let (mut tx, mut rx) = event_channel_with_capacity(4);
    let ti = ticker_info("AAAUSDT");
    assert_eq!(
        tx.send(Event::OrderFlowTrades(
            vec![normalized_trade(ti, 1, 10)].into_boxed_slice()
        )),
        SendOutcome::Delivered
    );
    assert_eq!(
        tx.send(Event::OrderFlow(OrderFlowEvent::Trade(normalized_trade(
            ti, 2, 11
        )))),
        SendOutcome::Coalesced
    );
    assert_eq!(
        tx.send(Event::OrderFlow(OrderFlowEvent::Trade(normalized_trade(
            ti, 3, 12
        )))),
        SendOutcome::Coalesced
    );
    let events = drain_events(&mut rx);
    assert_eq!(events.len(), 1);
    match &events[0] {
        Event::OrderFlowTrades(trades) => {
            let ids: Vec<_> = trades.iter().map(|trade| trade.trade_id).collect();
            assert_eq!(ids, vec![1, 2, 3]);
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

#[test]
fn mixed_ticker_orderflow_trades_partition_and_isolate_per_market() {
    let ti_a = ticker_info("AAAUSDT");
    let ti_b = ticker_info("BBBUSDT");
    let capacity = 4;
    let (mut tx, mut rx) = event_channel_with_capacity(capacity);

    // Mixed input is partitioned preserving first-seen ticker order and
    // exact per-ticker FIFO order.
    let mixed = vec![
        normalized_trade(ti_b, 1, 10),
        normalized_trade(ti_a, 10, 11),
        normalized_trade(ti_b, 2, 12),
        normalized_trade(ti_a, 20, 13),
    ]
    .into_boxed_slice();
    assert_eq!(
        tx.send(Event::OrderFlowTrades(mixed)),
        SendOutcome::Delivered
    );
    assert_eq!(tx.stats().high_water_mark, 2);

    // Further mixed input coalesces strictly per market without reordering.
    let follow_up = vec![
        normalized_trade(ti_a, 30, 14),
        normalized_trade(ti_b, 3, 15),
    ]
    .into_boxed_slice();
    assert_eq!(
        tx.send(Event::OrderFlowTrades(follow_up)),
        SendOutcome::Coalesced
    );
    assert_eq!(tx.stats().high_water_mark, 2);

    let events = drain_events(&mut rx);
    assert_eq!(events.len(), 2);
    match &events[0] {
        Event::OrderFlowTrades(trades) => {
            assert!(trades.iter().all(|trade| trade.ticker_info == ti_b));
            assert_eq!(orderflow_trade_ids(trades), vec![1, 2, 3]);
        }
        other => panic!("unexpected event: {other:?}"),
    }
    match &events[1] {
        Event::OrderFlowTrades(trades) => {
            assert!(trades.iter().all(|trade| trade.ticker_info == ti_a));
            assert_eq!(orderflow_trade_ids(trades), vec![10, 20, 30]);
        }
        other => panic!("unexpected event: {other:?}"),
    }

    // Overflowing market A sheds only its own trades and emits its Gap;
    // market B keeps its slot and coalesces without reordering.
    let capacity = 3;
    let (mut tx, mut rx) = event_channel_with_capacity(capacity);
    let initial = vec![
        normalized_trade(ti_a, 100, 100),
        normalized_trade(ti_b, 200, 101),
        normalized_trade(ti_a, 101, 102),
    ]
    .into_boxed_slice();
    assert_eq!(
        tx.send(Event::OrderFlowTrades(initial)),
        SendOutcome::Delivered
    );
    assert_eq!(
        tx.send(Event::OrderFlow(OrderFlowEvent::BookDelta(book_delta(
            ti_a, 1, 103
        )))),
        SendOutcome::Delivered
    );
    let mixed_overflow = vec![
        normalized_trade(ti_a, 102, 250),
        normalized_trade(ti_b, 201, 251),
    ]
    .into_boxed_slice();
    assert_eq!(
        tx.send(Event::OrderFlowTrades(mixed_overflow)),
        SendOutcome::Overflow
    );
    let stats = tx.stats();
    assert_eq!(stats.overflow_resyncs, 1);
    assert_eq!(stats.orderflow_gaps, 1);
    assert!(stats.high_water_mark <= capacity);

    let events = drain_events(&mut rx);
    assert_eq!(events.len(), 3);
    match &events[0] {
        Event::OrderFlowTrades(trades) => {
            assert!(trades.iter().all(|trade| trade.ticker_info == ti_b));
            assert_eq!(orderflow_trade_ids(trades), vec![200, 201]);
        }
        other => panic!("unexpected event: {other:?}"),
    }
    match &events[1] {
        Event::OrderFlow(OrderFlowEvent::BookDelta(delta)) => {
            assert_eq!(delta.ticker_info, ti_a);
        }
        other => panic!("unexpected event: {other:?}"),
    }
    match &events[2] {
        Event::OrderFlow(OrderFlowEvent::Quality {
            ticker_info,
            at,
            quality,
        }) => {
            assert_eq!(*ticker_info, ti_a);
            assert_eq!(*at, UnixMs::new(250));
            assert_eq!(*quality, OrderFlowDataQuality::Gap);
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

#[test]
fn mixed_ticker_orderflow_overflow_emits_gap_for_each_affected_market() {
    let ti_a = ticker_info("AAAUSDT");
    let ti_b = ticker_info("BBBUSDT");
    let ti_c = ticker_info("CCCUSDT");

    // Slot cap: each overflowed market sheds its own buffered slot so its
    // Gap can be recorded without crossing the capacity bound.
    let capacity = 4;
    let (mut tx, mut rx) = event_channel_with_capacity(capacity);
    let initial = vec![
        normalized_trade(ti_a, 1, 100),
        normalized_trade(ti_b, 2, 101),
    ]
    .into_boxed_slice();
    assert_eq!(
        tx.send(Event::OrderFlowTrades(initial)),
        SendOutcome::Delivered
    );
    for (ticker_info, update_id) in [(ti_a, 1), (ti_b, 2)] {
        assert_eq!(
            tx.send(Event::OrderFlow(OrderFlowEvent::BookDelta(book_delta(
                ticker_info,
                update_id,
                102
            )))),
            SendOutcome::Delivered
        );
    }
    let overflow = vec![
        normalized_trade(ti_a, 11, 250),
        normalized_trade(ti_b, 12, 251),
    ]
    .into_boxed_slice();
    assert_eq!(
        tx.send(Event::OrderFlowTrades(overflow)),
        SendOutcome::Overflow
    );
    let stats = tx.stats();
    assert_eq!(stats.overflow_resyncs, 2);
    assert_eq!(stats.orderflow_gaps, 2);
    assert!(stats.high_water_mark <= capacity);

    let events = drain_events(&mut rx);
    assert_eq!(events.len(), 4);
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, Event::OrderFlowTrades(_)))
    );
    assert!(matches!(
        &events[0],
        Event::OrderFlow(OrderFlowEvent::BookDelta(delta)) if delta.ticker_info == ti_a
    ));
    assert!(matches!(
        &events[1],
        Event::OrderFlow(OrderFlowEvent::BookDelta(delta)) if delta.ticker_info == ti_b
    ));
    assert!(matches!(
        &events[2],
        Event::OrderFlow(OrderFlowEvent::Quality {
            ticker_info,
            at,
            quality: OrderFlowDataQuality::Gap,
        }) if *ticker_info == ti_a && *at == UnixMs::new(250)
    ));
    assert!(matches!(
        &events[3],
        Event::OrderFlow(OrderFlowEvent::Quality {
            ticker_info,
            at,
            quality: OrderFlowDataQuality::Gap,
        }) if *ticker_info == ti_b && *at == UnixMs::new(251)
    ));

    // Global trade cap: every oversized market gets a Gap while an
    // unaffected market is still delivered within the slot bound.
    let max = MAX_QUEUED_ORDERFLOW_TRADES;
    let capacity = 4;
    let (mut tx, mut rx) = event_channel_with_capacity(capacity);
    let mut mixed = Vec::with_capacity(max * 2 + 1);
    for id in 0..=max as u64 {
        mixed.push(normalized_trade(ti_a, id, 5_000));
    }
    for id in 0..=max as u64 {
        mixed.push(normalized_trade(ti_b, id, 6_000));
    }
    mixed.push(normalized_trade(ti_c, 1, 7_000));
    assert_eq!(
        tx.send(Event::OrderFlowTrades(mixed.into_boxed_slice())),
        SendOutcome::Overflow
    );
    let stats = tx.stats();
    assert_eq!(stats.overflow_resyncs, 2);
    assert_eq!(stats.orderflow_gaps, 2);
    assert!(stats.high_water_mark <= capacity);

    let events = drain_events(&mut rx);
    assert_eq!(events.len(), 3);
    assert!(matches!(
        &events[0],
        Event::OrderFlow(OrderFlowEvent::Quality {
            ticker_info,
            at,
            quality: OrderFlowDataQuality::Gap,
        }) if *ticker_info == ti_a && *at == UnixMs::new(5_000)
    ));
    assert!(matches!(
        &events[1],
        Event::OrderFlow(OrderFlowEvent::Quality {
            ticker_info,
            at,
            quality: OrderFlowDataQuality::Gap,
        }) if *ticker_info == ti_b && *at == UnixMs::new(6_000)
    ));
    match &events[2] {
        Event::OrderFlowTrades(trades) => {
            assert!(trades.iter().all(|trade| trade.ticker_info == ti_c));
            assert_eq!(orderflow_trade_ids(trades), vec![1]);
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

#[test]
fn orderflow_quality_and_reconnect_are_sticky_and_never_coalesced() {
    let capacity = 4;
    let (mut tx, mut rx) = event_channel_with_capacity(capacity);
    let ti = ticker_info("AAAUSDT");
    assert_eq!(
        tx.send(quality_event(ti, 10, OrderFlowDataQuality::Gap)),
        SendOutcome::Delivered
    );
    assert_eq!(tx.send(reconnect_event(ti, 20)), SendOutcome::Delivered);
    assert_eq!(
        tx.send(quality_event(ti, 30, OrderFlowDataQuality::Healthy)),
        SendOutcome::Delivered
    );
    assert_eq!(
        tx.send(quality_event(ti, 31, OrderFlowDataQuality::Synchronizing)),
        SendOutcome::Delivered
    );
    assert_eq!(tx.stats().high_water_mark, capacity);

    // The queue is full of critical transitions; trade overflow must not
    // exceed the capacity or erase the undelivered Gap/Reconnect.
    assert_eq!(
        tx.send(Event::OrderFlowTrades(
            vec![normalized_trade(ti, 1, 40)].into_boxed_slice()
        )),
        SendOutcome::Overflow
    );
    assert_eq!(tx.stats().orderflow_gaps, 0);
    assert!(tx.stats().high_water_mark <= capacity);

    let events = drain_events(&mut rx);
    assert_eq!(events.len(), capacity);
    assert!(matches!(
        &events[0],
        Event::OrderFlow(OrderFlowEvent::Quality { quality: OrderFlowDataQuality::Gap, at, .. })
            if *at == UnixMs::new(10)
    ));
    assert!(matches!(
        &events[1],
        Event::OrderFlow(OrderFlowEvent::Reconnect { at, .. })
            if *at == UnixMs::new(20)
    ));
    assert!(matches!(
        &events[2],
        Event::OrderFlow(OrderFlowEvent::Quality { quality: OrderFlowDataQuality::Healthy, at, .. })
            if *at == UnixMs::new(30)
    ));
    assert!(matches!(
        &events[3],
        Event::OrderFlow(OrderFlowEvent::Quality { quality: OrderFlowDataQuality::Synchronizing, at, .. })
            if *at == UnixMs::new(31)
    ));
}

#[test]
fn closed_receiver_returns_closed_without_counting_overflow() {
    let (mut tx, rx) = event_channel_with_capacity(2);
    drop(rx);
    let ti = ticker_info("AAAUSDT");
    assert_eq!(
        tx.send(quality_event(ti, 1, OrderFlowDataQuality::Gap)),
        SendOutcome::Closed
    );
    assert_eq!(tx.stats().overflow_resyncs, 0);
}

#[test]
fn raw_frame_queue_enforces_slot_and_byte_caps() {
    let (mut tx, mut rx) = raw_frame_channel(4, 8);
    assert!(matches!(
        tx.try_send(Ok(vec![1, 2, 3, 4, 5])),
        RawTrySend::Sent
    ));
    assert!(matches!(
        tx.try_send(Ok(vec![1, 2, 3, 4, 5])),
        RawTrySend::Full(_)
    ));
    assert_eq!(rx.try_recv().unwrap().unwrap(), vec![1, 2, 3, 4, 5]);

    let (mut tx, mut rx) = raw_frame_channel(1, 1024);
    assert!(matches!(tx.try_send(Ok(vec![1])), RawTrySend::Sent));
    assert!(matches!(tx.try_send(Ok(vec![2])), RawTrySend::Full(_)));
    assert_eq!(rx.try_recv().unwrap().unwrap(), vec![1]);
    assert!(matches!(tx.try_send(Ok(vec![2])), RawTrySend::Sent));
}

#[test]
fn raw_frame_queue_admits_oversized_frame_into_empty_queue_then_blocks_next() {
    let (mut tx, mut rx) = raw_frame_channel(4, 8);

    assert!(matches!(tx.try_send(Ok(vec![0; 32])), RawTrySend::Sent));
    assert!(matches!(tx.try_send(Ok(vec![1])), RawTrySend::Full(_)));
    assert_eq!(rx.try_recv().unwrap().unwrap().len(), 32);

    assert!(matches!(tx.try_send(Ok(vec![1])), RawTrySend::Sent));
    assert!(matches!(tx.try_send(Ok(vec![0; 32])), RawTrySend::Full(_)));
    assert_eq!(rx.try_recv().unwrap().unwrap(), vec![1]);

    assert!(matches!(tx.try_send(Ok(vec![0; 32])), RawTrySend::Sent));
    assert_eq!(rx.try_recv().unwrap().unwrap().len(), 32);
}

struct DuplexPeer {
    reader: FragmentCollectorRead<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
    writer: WebSocketWrite<tokio::io::WriteHalf<tokio::io::DuplexStream>>,
}

impl DuplexPeer {
    async fn send_text(&mut self, payload: &'static [u8]) {
        self.writer
            .write_frame(Frame::text(Payload::Borrowed(payload)))
            .await
            .unwrap();
    }

    async fn next_ping(&mut self) {
        loop {
            let mut noop = |_frame: Frame<'_>| std::future::ready(Ok::<(), std::io::Error>(()));
            let frame = self.reader.read_frame(&mut noop).await.unwrap();
            if frame.opcode == OpCode::Text && frame.payload[..] == b"PING"[..] {
                return;
            }
        }
    }
}

fn spawn_duplex_connection(
    heartbeat_policy: HeartbeatPolicy,
    frame_tx: RawFrameSender,
    backpressure_timeout: Duration,
) -> (tokio::task::JoinHandle<()>, DuplexPeer) {
    let (client_stream, server_stream) = tokio::io::duplex(256 * 1024);
    let (client_read, client_write) = tokio::io::split(client_stream);
    let (mut ws_read, ws_write) = fastwebsockets::after_handshake_split(
        client_read,
        client_write,
        fastwebsockets::Role::Client,
    );
    ws_read.set_auto_pong(false);
    ws_read.set_auto_close(false);
    let reader = FragmentCollectorRead::new(ws_read);
    let connection = WsConnection::new_with_backpressure_timeout(
        reader,
        ws_write,
        heartbeat_policy,
        frame_tx,
        backpressure_timeout,
    );
    let handle = tokio::spawn(connection.run());

    let (server_read, server_write) = tokio::io::split(server_stream);
    let (mut server_ws_read, server_ws_write) = fastwebsockets::after_handshake_split(
        server_read,
        server_write,
        fastwebsockets::Role::Server,
    );
    server_ws_read.set_auto_pong(false);
    server_ws_read.set_auto_close(false);
    let peer = DuplexPeer {
        reader: FragmentCollectorRead::new(server_ws_read),
        writer: server_ws_write,
    };
    (handle, peer)
}

#[tokio::test]
async fn bounded_raw_frame_queue_services_heartbeat_and_recovers_after_transient_pressure() {
    let heartbeat =
        HeartbeatPolicy::periodic_text(b"PING", Duration::from_millis(25), Duration::from_secs(5));
    let (frame_tx, mut frame_rx) = raw_frame_channel(1, 1024);
    let (handle, mut peer) =
        spawn_duplex_connection(heartbeat, frame_tx, Duration::from_millis(400));

    peer.send_text(b"one").await;
    peer.send_text(b"two").await;

    tokio::time::timeout(Duration::from_millis(300), peer.next_ping())
        .await
        .expect("heartbeat must keep firing while the raw frame queue is full");

    let first = tokio::time::timeout(Duration::from_millis(200), frame_rx.next())
        .await
        .expect("queued frame timeout")
        .expect("frame item");
    assert_eq!(first.unwrap(), b"one".to_vec());
    let second = tokio::time::timeout(Duration::from_millis(300), frame_rx.next())
        .await
        .expect("blocked frame timeout")
        .expect("frame item");
    assert_eq!(second.unwrap(), b"two".to_vec());
    assert!(
        !handle.is_finished(),
        "transient backpressure must not disconnect"
    );
    handle.abort();
    let _ = handle.await;
}

#[tokio::test]
async fn bounded_raw_frame_queue_heartbeats_then_fails_with_explicit_backpressure_error() {
    let heartbeat =
        HeartbeatPolicy::periodic_text(b"PING", Duration::from_millis(20), Duration::from_secs(5));
    let (frame_tx, mut frame_rx) = raw_frame_channel(2, 1024);
    let (handle, mut peer) =
        spawn_duplex_connection(heartbeat, frame_tx, Duration::from_millis(250));

    peer.send_text(b"f1").await;
    peer.send_text(b"f2").await;
    peer.send_text(b"f3").await;

    tokio::time::timeout(Duration::from_millis(250), peer.next_ping())
        .await
        .expect("heartbeat must fire while the raw frame queue is full");
    tokio::time::timeout(Duration::from_secs(2), handle)
        .await
        .expect("connection task must end after sustained backpressure")
        .unwrap();
    let item = tokio::time::timeout(Duration::from_secs(1), frame_rx.next())
        .await
        .expect("backpressure error timeout");
    match item {
        Some(Err(reason)) => assert_eq!(reason, RAW_FRAME_BACKPRESSURE_ERROR),
        other => panic!("expected explicit backpressure error, got {other:?}"),
    }
    assert!(frame_rx.next().await.is_none());
}

#[tokio::test]
async fn channel_stream_drop_aborts_session_task_and_io_handle() {
    let (client, mut server) = tokio::io::duplex(64 * 1024);
    let drop_signal = Arc::new(AtomicBool::new(false));
    let adapter = MockAdapter::new(WsTransport::from_duplex(client), Arc::clone(&drop_signal));
    let streams: Arc<[StreamKind]> = Arc::from(vec![depth_stream(ticker_info("AAAUSDT"))]);
    let mut stream = WsSession::new(streams).run(adapter);
    let connected = tokio::time::timeout(Duration::from_secs(2), stream.next())
        .await
        .expect("connected event timeout");
    assert!(matches!(connected, Some(Event::Connected(_))));

    drop(stream);
    let wait_drop = async {
        while !drop_signal.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(2), wait_drop)
        .await
        .expect("session task must abort when ChannelStream is dropped");

    let mut buf = [0u8; 16];
    let closed = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match server.read(&mut buf).await {
                Ok(0) | Err(_) => break true,
                Ok(_) => continue,
            }
        }
    })
    .await
    .expect("io task must close the transport");
    assert!(closed);
}

struct DropSignalGuard(Arc<AtomicBool>);

impl Drop for DropSignalGuard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

struct SessionTestAdapter {
    transport: Option<WsTransport>,
    events: Vec<Event>,
    heartbeat_policy: HeartbeatPolicy,
    _drop_signal: DropSignalGuard,
}

impl WsAdapter for SessionTestAdapter {
    fn heartbeat_policy(&self) -> HeartbeatPolicy {
        self.heartbeat_policy
    }

    async fn connect(&mut self) -> Result<WsTransport, String> {
        self.transport
            .take()
            .ok_or_else(|| "mock transport already used".to_string())
    }

    async fn on_connected(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    async fn on_text(&mut self, _payload: &[u8]) -> Result<Vec<Event>, String> {
        Ok(Vec::new())
    }

    async fn on_disconnected(&mut self, _reason: &str) -> Vec<Event> {
        Vec::new()
    }
}

struct OverflowDisconnectAdapter {
    transport: Option<WsTransport>,
    on_text_events: Option<Vec<Event>>,
    reconnect_tickers: Vec<TickerInfo>,
    _drop_signal: DropSignalGuard,
}

impl WsAdapter for OverflowDisconnectAdapter {
    fn heartbeat_policy(&self) -> HeartbeatPolicy {
        HeartbeatPolicy::server_driven(Duration::from_secs(30))
    }

    async fn connect(&mut self) -> Result<WsTransport, String> {
        self.transport
            .take()
            .ok_or_else(|| "mock transport already used".to_string())
    }

    async fn on_connected(&mut self) -> Vec<Event> {
        Vec::new()
    }

    async fn on_text(&mut self, _payload: &[u8]) -> Result<Vec<Event>, String> {
        Ok(self.on_text_events.take().unwrap_or_default())
    }

    async fn on_disconnected(&mut self, _reason: &str) -> Vec<Event> {
        let mut events = Vec::new();
        for (index, ticker_info) in self.reconnect_tickers.iter().enumerate() {
            events.push(Event::OrderFlowTrades(
                vec![normalized_trade(
                    *ticker_info,
                    1 + index as u64,
                    100 + index as u64,
                )]
                .into_boxed_slice(),
            ));
        }
        events.extend(
            self.reconnect_tickers
                .iter()
                .map(|ticker_info| reconnect_event(*ticker_info, 9_999)),
        );
        events
    }
}

fn saturated_critical_events(ticker_info: TickerInfo, count: usize) -> Vec<Event> {
    (0..count)
        .map(|idx| {
            let at = (idx as u64) * 2;
            if idx % 2 == 0 {
                quality_event(ticker_info, at, OrderFlowDataQuality::Gap)
            } else {
                reconnect_event(ticker_info, at + 1)
            }
        })
        .collect()
}

fn session_duplex_transport() -> (WsTransport, DuplexPeer) {
    let (client_stream, server_stream) = tokio::io::duplex(256 * 1024);
    let transport = WsTransport::from_duplex(client_stream);
    let (server_read, server_write) = tokio::io::split(server_stream);
    let (mut server_ws_read, server_ws_write) = fastwebsockets::after_handshake_split(
        server_read,
        server_write,
        fastwebsockets::Role::Server,
    );
    server_ws_read.set_auto_pong(false);
    server_ws_read.set_auto_close(false);
    let peer = DuplexPeer {
        reader: FragmentCollectorRead::new(server_ws_read),
        writer: server_ws_write,
    };
    (transport, peer)
}

fn book_delta_with_levels(
    ticker_info: TickerInfo,
    update_id: u64,
    receive_ms: u64,
    levels: usize,
) -> Event {
    let mut delta = book_delta(ticker_info, update_id, receive_ms);
    delta.bids = (0..levels)
        .map(|idx| BookLevelDelta {
            price: Price::from_f64(100.0 + idx as f64),
            previous_qty: Qty::from_f64(0.0),
            current_qty: Qty::from_f64(1.0),
        })
        .collect::<Vec<_>>()
        .into_boxed_slice();
    Event::OrderFlow(OrderFlowEvent::BookDelta(delta))
}

#[test]
fn stalled_consumer_repeated_reconnects_stay_bounded_and_preserve_boundaries() {
    let capacity = 6;
    let (mut tx, mut rx) = event_channel_with_capacity(capacity);
    let ti = ticker_info("AAAUSDT");
    let stream = depth_stream(ti);
    let streams: Arc<[StreamKind]> = Arc::from(vec![stream]);
    let depth = depth_with_bid(100.0);

    for cycle in 0..64u64 {
        assert_eq!(
            tx.send(Event::Connected(Arc::clone(&streams))),
            SendOutcome::Delivered
        );
        let _ = tx.send(depth_event(stream, cycle + 1, &depth));
        assert_eq!(
            tx.send(Event::Disconnected(
                Arc::clone(&streams),
                format!("cycle-{cycle}"),
            )),
            SendOutcome::Delivered
        );
        assert!(tx.stats().high_water_mark <= capacity);
    }
    assert_eq!(tx.stats().high_water_mark, capacity);

    let events = drain_events(&mut rx);
    assert_eq!(events.len(), 5);
    assert!(matches!(
        &events[0],
        Event::Connected(streams) if streams.len() == 1 && streams[0] == stream
    ));
    assert!(matches!(
        &events[1],
        Event::Disconnected(streams, reason)
            if streams.len() == 1 && streams[0] == stream && reason == "cycle-0"
    ));
    assert!(matches!(
        &events[2],
        Event::Connected(streams) if streams.len() == 1 && streams[0] == stream
    ));
    assert!(matches!(
        &events[3],
        Event::DepthReceived(event_stream, time, _)
            if *event_stream == stream && *time == UnixMs::new(2)
    ));
    assert!(matches!(
        &events[4],
        Event::Disconnected(streams, reason)
            if streams.len() == 1 && streams[0] == stream && reason == "cycle-63"
    ));
}

#[tokio::test]
async fn critical_queue_saturation_waits_and_recovers_without_dropping() {
    let capacity = 3;
    let (mut tx, mut rx) = event_channel_with_capacity(capacity);
    let ti = ticker_info("AAAUSDT");
    assert_eq!(
        tx.send(quality_event(ti, 1, OrderFlowDataQuality::Gap)),
        SendOutcome::Delivered
    );
    assert_eq!(tx.send(reconnect_event(ti, 2)), SendOutcome::Delivered);
    assert_eq!(
        tx.send(quality_event(ti, 3, OrderFlowDataQuality::Healthy)),
        SendOutcome::Delivered
    );
    assert_eq!(tx.stats().high_water_mark, capacity);

    match tx.try_send_critical(reconnect_event(ti, 4)) {
        CriticalSendOutcome::Full(Event::OrderFlow(OrderFlowEvent::Reconnect {
            ticker_info,
            at,
        })) => {
            assert_eq!(ticker_info, ti);
            assert_eq!(at, UnixMs::new(4));
        }
        CriticalSendOutcome::Full(_) => panic!("returned a different critical event"),
        CriticalSendOutcome::Done(_) => panic!("saturated critical queue must return Full"),
    }

    let mut pending = Box::pin(async {
        let mut outcomes = Vec::new();
        for event in [
            reconnect_event(ti, 4),
            quality_event(ti, 5, OrderFlowDataQuality::Synchronizing),
            reconnect_event(ti, 6),
        ] {
            outcomes.push(tx.send_critical_async(event).await);
        }
        outcomes
    });
    assert!(
        tokio::time::timeout(Duration::from_millis(25), &mut pending)
            .await
            .is_err(),
        "critical send must wait while the queue is saturated"
    );

    let initial = drain_events(&mut rx);
    assert_eq!(initial.len(), capacity);
    let outcomes = tokio::time::timeout(Duration::from_secs(1), &mut pending)
        .await
        .expect("blocked critical sends must resume after drain");
    assert!(
        outcomes
            .iter()
            .all(|outcome| *outcome == SendOutcome::Delivered)
    );
    drop(pending);
    assert!(tx.stats().high_water_mark <= capacity);

    let mut events = initial;
    events.extend(drain_events(&mut rx));
    assert_eq!(events.len(), 6);
    assert!(matches!(
        &events[0],
        Event::OrderFlow(OrderFlowEvent::Quality {
            ticker_info,
            at,
            quality: OrderFlowDataQuality::Gap,
        }) if *ticker_info == ti && *at == UnixMs::new(1)
    ));
    assert!(matches!(
        &events[1],
        Event::OrderFlow(OrderFlowEvent::Reconnect { ticker_info, at })
            if *ticker_info == ti && *at == UnixMs::new(2)
    ));
    assert!(matches!(
        &events[2],
        Event::OrderFlow(OrderFlowEvent::Quality {
            ticker_info,
            at,
            quality: OrderFlowDataQuality::Healthy,
        }) if *ticker_info == ti && *at == UnixMs::new(3)
    ));
    assert!(matches!(
        &events[3],
        Event::OrderFlow(OrderFlowEvent::Reconnect { ticker_info, at })
            if *ticker_info == ti && *at == UnixMs::new(4)
    ));
    assert!(matches!(
        &events[4],
        Event::OrderFlow(OrderFlowEvent::Quality {
            ticker_info,
            at,
            quality: OrderFlowDataQuality::Synchronizing,
        }) if *ticker_info == ti && *at == UnixMs::new(5)
    ));
    assert!(matches!(
        &events[5],
        Event::OrderFlow(OrderFlowEvent::Reconnect { ticker_info, at })
            if *ticker_info == ti && *at == UnixMs::new(6)
    ));
}

#[tokio::test]
async fn cancellation_while_blocked_on_critical_backpressure_exits_cleanly() {
    let ti = ticker_info("AAAUSDT");
    let (mut tx, rx) = event_channel_with_capacity(1);
    assert_eq!(
        tx.send(quality_event(ti, 1, OrderFlowDataQuality::Gap)),
        SendOutcome::Delivered
    );
    let mut send_fut = Box::pin(tx.send_critical_async(reconnect_event(ti, 2)));
    assert!(
        tokio::time::timeout(Duration::from_millis(20), &mut send_fut)
            .await
            .is_err()
    );
    drop(rx);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), &mut send_fut)
            .await
            .expect("blocked critical send must be cancelled"),
        SendOutcome::Closed
    );
    drop(send_fut);

    let (mut tx, rx) = event_channel_with_capacity(1);
    assert_eq!(
        tx.send(quality_event(ti, 3, OrderFlowDataQuality::Gap)),
        SendOutcome::Delivered
    );
    let mut wait_fut = Box::pin(tx.wait_for_capacity());
    assert!(
        tokio::time::timeout(Duration::from_millis(20), &mut wait_fut)
            .await
            .is_err()
    );
    drop(rx);
    assert!(
        !tokio::time::timeout(Duration::from_secs(1), &mut wait_fut)
            .await
            .expect("blocked capacity wait must be cancelled")
    );
    drop(wait_fut);

    let (client, mut server) = tokio::io::duplex(64 * 1024);
    let drop_signal = Arc::new(AtomicBool::new(false));
    let streams: Arc<[StreamKind]> = Arc::from(vec![depth_stream(ti)]);
    let adapter = SessionTestAdapter {
        transport: Some(WsTransport::from_duplex(client)),
        events: saturated_critical_events(ti, EVENT_QUEUE_CAPACITY),
        heartbeat_policy: HeartbeatPolicy::server_driven(Duration::from_secs(30)),
        _drop_signal: DropSignalGuard(Arc::clone(&drop_signal)),
    };
    let stream = WsSession::new(streams).run(adapter);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!drop_signal.load(Ordering::SeqCst));

    drop(stream);
    let wait_drop = async {
        while !drop_signal.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(2), wait_drop)
        .await
        .expect("session task must exit when ChannelStream is dropped");

    let mut buf = [0u8; 16];
    let closed = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match server.read(&mut buf).await {
                Ok(0) | Err(_) => break true,
                Ok(_) => continue,
            }
        }
    })
    .await
    .expect("io task must close the transport");
    assert!(closed);
}

#[test]
fn payload_memory_bounds_enforce_book_delta_levels_and_truncate_disconnect_reasons() {
    let capacity = 4;
    let (mut tx, mut rx) = event_channel_with_capacity(capacity);
    let ti = ticker_info("AAAUSDT");
    let oversized =
        book_delta_with_levels(ti, 1, 100, MAX_QUEUED_BOOK_DELTA_LEVELS.saturating_add(1));
    assert_eq!(tx.send(oversized), SendOutcome::Delivered);
    assert_eq!(tx.stats().high_water_mark, 1);

    assert_eq!(
        tx.send(book_delta_with_levels(ti, 2, 250, 1)),
        SendOutcome::Overflow
    );
    let stats = tx.stats();
    assert_eq!(stats.overflow_resyncs, 1);
    assert_eq!(stats.orderflow_gaps, 1);
    assert!(stats.high_water_mark <= capacity);

    let events = drain_events(&mut rx);
    assert_eq!(events.len(), 1);
    assert!(matches!(
        &events[0],
        Event::OrderFlow(OrderFlowEvent::Quality {
            ticker_info,
            at,
            quality: OrderFlowDataQuality::Gap,
        }) if *ticker_info == ti && *at == UnixMs::new(250)
    ));

    let (mut tx, mut rx) = event_channel_with_capacity(2);
    let streams: Arc<[StreamKind]> = Arc::from(vec![depth_stream(ti)]);
    let long_reason = "é".repeat(MAX_DISCONNECT_REASON_CHARS + 50);
    assert_eq!(
        tx.send(Event::Disconnected(Arc::clone(&streams), long_reason)),
        SendOutcome::Delivered
    );
    let events = drain_events(&mut rx);
    assert_eq!(events.len(), 1);
    let expected_reason = format!("{} (truncated)", "é".repeat(MAX_DISCONNECT_REASON_CHARS));
    match &events[0] {
        Event::Disconnected(actual_streams, reason) => {
            assert_eq!(actual_streams.as_ref(), streams.as_ref());
            assert_eq!(reason, &expected_reason);
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

#[tokio::test]
async fn stalled_event_consumer_does_not_block_heartbeats_indefinitely() {
    let ti = ticker_info("AAAUSDT");
    let (transport, mut peer) = session_duplex_transport();
    let drop_signal = Arc::new(AtomicBool::new(false));
    let capacity = 4;
    let critical_send_timeout = Duration::from_millis(150);
    let adapter = SessionTestAdapter {
        transport: Some(transport),
        events: saturated_critical_events(ti, capacity),
        heartbeat_policy: HeartbeatPolicy::periodic_text(
            b"PING",
            Duration::from_millis(20),
            Duration::from_secs(5),
        ),
        _drop_signal: DropSignalGuard(Arc::clone(&drop_signal)),
    };
    let streams: Arc<[StreamKind]> = Arc::from(vec![depth_stream(ti)]);
    let mut stream =
        WsSession::new(streams).run_with_test_limits(adapter, capacity, critical_send_timeout);

    tokio::time::timeout(Duration::from_millis(500), peer.next_ping())
        .await
        .expect("heartbeat must be sent while the consumer is stalled");

    let closed = tokio::time::timeout(Duration::from_secs(2), async {
        let mut noop = |_frame: Frame<'_>| std::future::ready(Ok::<(), std::io::Error>(()));
        loop {
            if peer.reader.read_frame(&mut noop).await.is_err() {
                break;
            }
        }
    })
    .await;
    assert!(
        closed.is_ok(),
        "connection must disconnect after the bounded critical send timeout"
    );

    let mut drained = Vec::with_capacity(capacity);
    for _ in 0..capacity {
        let event = tokio::time::timeout(Duration::from_secs(1), stream.next())
            .await
            .expect("queued critical event timeout")
            .expect("session stream closed before queued events drained");
        drained.push(event);
    }
    assert_eq!(drained.len(), capacity);
    let trailing = tokio::time::timeout(Duration::from_secs(1), stream.next())
        .await
        .expect("trailing disconnect event timeout");
    match trailing {
        Some(Event::Disconnected(_, reason)) => {
            assert_eq!(reason, EVENT_QUEUE_OVERFLOW_REASON);
        }
        other => panic!("expected overflow disconnect, got {other:?}"),
    }

    drop(stream);
    let wait_drop = async {
        while !drop_signal.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(2), wait_drop)
        .await
        .expect("session task must exit after ChannelStream drop");
}

#[tokio::test]
async fn session_disconnect_after_overflow_delivers_reconnect_for_all_markets() {
    let ti_a = ticker_info("AAAUSDT");
    let ti_b = ticker_info("BBBUSDT");
    let streams: Arc<[StreamKind]> = Arc::from(vec![trades_stream(ti_a), trades_stream(ti_b)]);
    let (transport, mut peer) = session_duplex_transport();
    let drop_signal = Arc::new(AtomicBool::new(false));
    let adapter = OverflowDisconnectAdapter {
        transport: Some(transport),
        on_text_events: Some(vec![Event::OrderFlowTrades(
            vec![normalized_trade(ti_a, 50, 300)].into_boxed_slice(),
        )]),
        reconnect_tickers: vec![ti_a, ti_b],
        _drop_signal: DropSignalGuard(Arc::clone(&drop_signal)),
    };
    let mut stream =
        WsSession::new(streams).run_with_test_limits(adapter, 1, Duration::from_secs(30));

    // The queue holds the initial Connected event (capacity 1). The next
    // outbound batch overflows it and forces a disconnect; on_disconnected
    // flushes overflowing trade batches before the Reconnect markers.
    peer.send_text(b"trigger").await;

    let mut reconnects = Vec::new();
    let collect = async {
        while reconnects.len() < 2 {
            let Some(event) = stream.next().await else {
                break;
            };
            if let Event::OrderFlow(OrderFlowEvent::Reconnect { ticker_info, .. }) = event {
                reconnects.push(ticker_info);
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(2), collect)
        .await
        .expect("overflow must not suppress reconnect events");
    assert_eq!(reconnects, vec![ti_a, ti_b]);

    drop(stream);
    let wait_drop = async {
        while !drop_signal.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(2), wait_drop)
        .await
        .expect("session task must exit after ChannelStream drop");
}

const WS_BENCH_MARKETS: [&str; 8] = [
    "BTCUSDT", "ETHUSDT", "SOLUSDT", "BNBUSDT", "XRPUSDT", "ADAUSDT", "AVAXUSDT", "DOGEUSDT",
];
const WS_BENCH_FILL_ROUNDS: usize = 53;
const WS_BENCH_REFILL_SLOTS: usize = 3;
const WS_BENCH_RAW_FRAME_BYTES: usize = 256;
const WS_BENCH_RAW_SMALL_OVERFLOW: usize = 16;
const WS_BENCH_RAW_LARGE_DIVISOR: usize = 64;
const WS_BENCH_RAW_LARGE_OVERFLOW: usize = 4;

#[derive(Clone, Copy)]
struct WsBenchCycleStats {
    event_sends: usize,
    drained_events: usize,
    event_stats: EventQueueStats,
    raw_slot_sent: usize,
    raw_slot_full: usize,
    raw_slot_peak: usize,
    raw_byte_sent: usize,
    raw_byte_full: usize,
    raw_byte_peak: usize,
}

fn run_ws_backpressure_cycle() -> WsBenchCycleStats {
    let infos: Vec<TickerInfo> = WS_BENCH_MARKETS
        .iter()
        .map(|symbol| ticker_info(symbol))
        .collect();
    let depth_streams: Vec<StreamKind> = infos.iter().map(|info| depth_stream(*info)).collect();
    let kline_streams: Vec<StreamKind> = infos.iter().map(|info| kline_stream(*info)).collect();
    let trade_streams: Vec<StreamKind> = infos.iter().map(|info| trades_stream(*info)).collect();

    let (mut tx, mut rx) = event_channel();
    let mut event_sends = 0usize;

    // Depth burst: 8 markets x 4 snapshots (1 delivered + 3 coalesced each).
    for (market_index, stream) in depth_streams.iter().enumerate() {
        for update in 0..4u64 {
            let depth = depth_with_bid(100.0 + market_index as f64 + update as f64);
            let _ = tx.send(depth_event(*stream, 100 + update, &depth));
            event_sends += 1;
        }
    }

    // Kline burst: 8 markets x 4 buckets x 2 updates (same bucket coalesces).
    for stream in &kline_streams {
        for bucket in 0..4u64 {
            for _ in 0..2 {
                let _ = tx.send(Event::KlineReceived(
                    *stream,
                    kline(100 + bucket, 1.0 + bucket as f64),
                ));
                event_sends += 1;
            }
        }
    }

    // Trade burst: 8 markets x 4 batches of 4 trades (first delivered, rest merge).
    for stream in &trade_streams {
        for batch in 0..4u64 {
            let trades = (0..4u64)
                .map(|offset| trade(batch * 4 + offset + 1, 1_000 + batch * 10 + offset))
                .collect::<Vec<_>>();
            let _ = tx.send(trades_event(*stream, 2_000 + batch, trades));
            event_sends += 1;
        }
    }

    // Orderflow burst: book deltas plus single normalized trades per ticker.
    for (market_index, info) in infos.iter().enumerate() {
        for delta in 0..4u64 {
            let _ = tx.send(Event::OrderFlow(OrderFlowEvent::BookDelta(book_delta(
                *info,
                1 + delta,
                3_000 + market_index as u64 * 10 + delta,
            ))));
            event_sends += 1;
        }
        for trade_index in 0..3u64 {
            let _ = tx.send(Event::OrderFlow(OrderFlowEvent::Trade(normalized_trade(
                *info,
                trade_index + 1,
                4_000 + market_index as u64 * 10 + trade_index,
            ))));
            event_sends += 1;
        }
    }

    // Fill the event queue to capacity with distinct kline timestamps; each
    // timestamp is updated twice so the second update coalesces.
    for round in 0..WS_BENCH_FILL_ROUNDS as u64 {
        for stream in &kline_streams {
            for _ in 0..2 {
                let _ = tx.send(Event::KlineReceived(*stream, kline(1_000 + round, 2.0)));
                event_sends += 1;
            }
        }
    }

    // Saturated orderflow recovery: with the queue full, each new book
    // delta sheds that ticker's queued deltas and emits an explicit Gap.
    for (market_index, info) in infos.iter().enumerate() {
        if market_index > 0 {
            for slot in 0..WS_BENCH_REFILL_SLOTS as u64 {
                let _ = tx.send(Event::KlineReceived(
                    kline_streams[0],
                    kline(5_000 + market_index as u64 * 10 + slot, 3.0),
                ));
                event_sends += 1;
            }
        }
        let outcome = tx.send(Event::OrderFlow(OrderFlowEvent::BookDelta(book_delta(
            *info,
            100 + market_index as u64,
            9_000 + market_index as u64,
        ))));
        assert_eq!(outcome, SendOutcome::Overflow);
        event_sends += 1;
    }

    let event_stats = tx.stats();
    let drained = drain_events(&mut rx);
    let drained_events = drained.len();
    std::hint::black_box(drained_events);

    let (mut raw_tx, mut raw_rx) =
        raw_frame_channel(RAW_FRAME_QUEUE_CAPACITY, RAW_FRAME_QUEUE_BYTE_CAPACITY);
    let mut raw_slot_sent = 0usize;
    let mut raw_slot_full = 0usize;
    for index in 0..RAW_FRAME_QUEUE_CAPACITY + WS_BENCH_RAW_SMALL_OVERFLOW {
        let mut payload = vec![0u8; WS_BENCH_RAW_FRAME_BYTES];
        payload[0] = index as u8;
        match raw_tx.try_send(Ok(payload)) {
            RawTrySend::Sent => raw_slot_sent += 1,
            RawTrySend::Full(_) => raw_slot_full += 1,
            RawTrySend::Closed => panic!("raw frame queue closed unexpectedly"),
        }
    }
    let raw_slot_peak = raw_slot_sent.min(RAW_FRAME_QUEUE_CAPACITY);
    let mut drained_raw_bytes = 0usize;
    while let Some(frame) = raw_rx.try_recv() {
        drained_raw_bytes += frame.expect("raw frame").len();
    }
    std::hint::black_box(drained_raw_bytes);

    let large_frame_bytes = RAW_FRAME_QUEUE_BYTE_CAPACITY / WS_BENCH_RAW_LARGE_DIVISOR;
    let large_frames_fit = RAW_FRAME_QUEUE_BYTE_CAPACITY / large_frame_bytes;
    let mut raw_byte_sent = 0usize;
    let mut raw_byte_full = 0usize;
    for _ in 0..large_frames_fit + WS_BENCH_RAW_LARGE_OVERFLOW {
        match raw_tx.try_send(Ok(vec![0u8; large_frame_bytes])) {
            RawTrySend::Sent => raw_byte_sent += 1,
            RawTrySend::Full(_) => raw_byte_full += 1,
            RawTrySend::Closed => panic!("raw frame queue closed unexpectedly"),
        }
    }
    let raw_byte_peak = raw_byte_sent * large_frame_bytes;
    while let Some(frame) = raw_rx.try_recv() {
        std::hint::black_box(frame.expect("raw frame").len());
    }

    WsBenchCycleStats {
        event_sends,
        drained_events,
        event_stats,
        raw_slot_sent,
        raw_slot_full,
        raw_slot_peak,
        raw_byte_sent,
        raw_byte_full,
        raw_byte_peak,
    }
}

fn ws_bench_percentile(sorted: &[f64], fraction: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let last = sorted.len() - 1;
    let index = ((last as f64) * fraction).round() as usize;
    sorted[index.min(last)]
}

fn ws_bench_format_latency(ns: f64) -> String {
    if ns >= 1_000_000.0 {
        format!("{:.2} ms", ns / 1_000_000.0)
    } else if ns >= 1_000.0 {
        format!("{:.2} us", ns / 1_000.0)
    } else {
        format!("{ns:.1} ns")
    }
}

fn ws_bench_format_rate(rate: f64) -> String {
    if rate >= 1e9 {
        format!("{:.2} G/s", rate / 1e9)
    } else if rate >= 1e6 {
        format!("{:.2} M/s", rate / 1e6)
    } else if rate >= 1e3 {
        format!("{:.2} K/s", rate / 1e3)
    } else {
        format!("{rate:.0} /s")
    }
}

#[test]
#[ignore = "release replay benchmark; run with --ignored --nocapture"]
fn ws_backpressure_replay_benchmark() {
    let first = run_ws_backpressure_cycle();
    assert_eq!(first.event_stats.coalesced_depth, 24);
    assert_eq!(first.event_stats.coalesced_kline, 32 + 424);
    assert_eq!(first.event_stats.coalesced_trade_batches, 24);
    assert_eq!(first.event_stats.orderflow_gaps, 8);
    assert_eq!(first.event_stats.overflow_resyncs, 8);
    assert_eq!(first.event_stats.high_water_mark, EVENT_QUEUE_CAPACITY);
    assert_eq!(first.drained_events, 509);
    assert_eq!(first.raw_slot_sent, RAW_FRAME_QUEUE_CAPACITY);
    assert_eq!(first.raw_slot_full, WS_BENCH_RAW_SMALL_OVERFLOW);
    assert_eq!(first.raw_slot_peak, RAW_FRAME_QUEUE_CAPACITY);
    assert_eq!(first.raw_byte_sent, 64);
    assert_eq!(first.raw_byte_full, WS_BENCH_RAW_LARGE_OVERFLOW);
    assert_eq!(first.raw_byte_peak, RAW_FRAME_QUEUE_BYTE_CAPACITY);

    let warmup_start = std::time::Instant::now();
    let mut warmup_ops = 0usize;
    while warmup_start.elapsed() < std::time::Duration::from_millis(20) && warmup_ops < 500 {
        std::hint::black_box(run_ws_backpressure_cycle());
        warmup_ops += 1;
    }

    let mut probe_iters = 1usize;
    let per_op_ns = loop {
        let start = std::time::Instant::now();
        for _ in 0..probe_iters {
            std::hint::black_box(run_ws_backpressure_cycle());
        }
        let elapsed = start.elapsed().as_nanos() as f64;
        if elapsed >= 1_000_000.0 || probe_iters >= 1 << 12 {
            break (elapsed / probe_iters as f64).max(1.0);
        }
        probe_iters = (probe_iters * 2).min(1 << 12);
    };
    let samples = if per_op_ns > 25_000_000.0 { 15 } else { 21 };
    let iters_per_sample = ((8_000_000.0 / per_op_ns).ceil() as usize).clamp(1, 1 << 12);
    let mut latencies = Vec::with_capacity(samples);
    for _ in 0..samples {
        let start = std::time::Instant::now();
        for _ in 0..iters_per_sample {
            std::hint::black_box(run_ws_backpressure_cycle());
        }
        let elapsed = start.elapsed().as_nanos() as f64;
        latencies.push(elapsed / iters_per_sample as f64);
    }
    latencies.sort_by(|left, right| left.total_cmp(right));
    let median = ws_bench_percentile(&latencies, 0.5);
    let p95 = ws_bench_percentile(&latencies, 0.95);
    let p99 = ws_bench_percentile(&latencies, 0.99);
    let total_items = first.event_sends
        + first.raw_slot_sent
        + first.raw_slot_full
        + first.raw_byte_sent
        + first.raw_byte_full;
    let throughput = total_items as f64 * 1e9 / median;

    println!("ws_backpressure_replay_benchmark");
    println!(
        "latency is per full replay cycle; throughput counts event-queue sends plus raw-frame send attempts"
    );
    println!(
        "{:<32} {:>10} {:>10} {:>10} {:>12} {:>10} {:>12} {:>9} {:>9}",
        "case",
        "median",
        "p95",
        "p99",
        "throughput",
        "queue_hwm",
        "co_d/k/t",
        "of_gaps",
        "overflow"
    );
    println!(
        "{:<32} {:>10} {:>10} {:>10} {:>12} {:>10} {:>12} {:>9} {:>9}",
        "depth+kline+trade+orderflow",
        ws_bench_format_latency(median),
        ws_bench_format_latency(p95),
        ws_bench_format_latency(p99),
        ws_bench_format_rate(throughput),
        first.event_stats.high_water_mark,
        format!(
            "{}/{}/{}",
            first.event_stats.coalesced_depth,
            first.event_stats.coalesced_kline,
            first.event_stats.coalesced_trade_batches
        ),
        first.event_stats.orderflow_gaps,
        first.event_stats.overflow_resyncs,
    );
    println!(
        "  event_queue sends={} drained_events={} coalesced_depth={} coalesced_kline={} coalesced_trade_batches={} orderflow_gaps={} overflow_resyncs={} high_water_mark={}",
        first.event_sends,
        first.drained_events,
        first.event_stats.coalesced_depth,
        first.event_stats.coalesced_kline,
        first.event_stats.coalesced_trade_batches,
        first.event_stats.orderflow_gaps,
        first.event_stats.overflow_resyncs,
        first.event_stats.high_water_mark,
    );
    println!(
        "  raw_frame_queue slot_capacity={} byte_capacity={} slot_sent={} slot_full={} slot_hwm={} byte_sent={} byte_full={} byte_hwm={} raw_peak_bytes={}",
        RAW_FRAME_QUEUE_CAPACITY,
        RAW_FRAME_QUEUE_BYTE_CAPACITY,
        first.raw_slot_sent,
        first.raw_slot_full,
        first.raw_slot_peak,
        first.raw_byte_sent,
        first.raw_byte_full,
        first.raw_byte_peak,
        first.raw_byte_peak,
    );
}
