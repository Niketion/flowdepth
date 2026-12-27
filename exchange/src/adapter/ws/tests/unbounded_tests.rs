use super::super::event_queue::{EventQueueStats, SendOutcome, event_channel};
use super::super::*;
use super::test_support::*;
use crate::orderflow::{OrderFlowDataQuality, OrderFlowEvent};
use futures::StreamExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::AsyncReadExt;

#[test]
fn unbounded_channel_delivers_every_event_without_coalescing_or_overflow() {
    let (mut tx, mut rx) = event_channel();
    let ti = ticker_info("AAAUSDT");
    let stream_d = depth_stream(ti);
    let stream_k = kline_stream(ti);
    let stream_t = trades_stream(ti);
    let mut expected = Vec::new();

    for i in 0..100 {
        let event =
            Event::DepthReceived(stream_d, UnixMs::new(i), depth_with_bid(100.0 + i as f64));
        assert_eq!(tx.send(event.clone()), SendOutcome::Delivered);
        expected.push(event);
    }
    for i in 0..20 {
        let event = Event::KlineReceived(stream_k, kline(100, 1.0 + i as f64));
        assert_eq!(tx.send(event.clone()), SendOutcome::Delivered);
        expected.push(event);
    }
    for i in 0..10 {
        let event = Event::TradesReceived(
            stream_t,
            UnixMs::new(i),
            vec![trade(i, i)].into_boxed_slice(),
        );
        assert_eq!(tx.send(event.clone()), SendOutcome::Delivered);
        expected.push(event);
    }
    for i in 0..10 {
        let event = Event::OrderFlowTrades(vec![normalized_trade(ti, i, i)].into_boxed_slice());
        assert_eq!(tx.send(event.clone()), SendOutcome::Delivered);
        expected.push(event);
    }
    for i in 0..10 {
        let event = Event::OrderFlow(OrderFlowEvent::BookDelta(book_delta(ti, i, i)));
        assert_eq!(tx.send(event.clone()), SendOutcome::Delivered);
        expected.push(event);
    }
    let gap = quality_event(ti, 50, OrderFlowDataQuality::Gap);
    assert_eq!(tx.send(gap.clone()), SendOutcome::Delivered);
    expected.push(gap);
    let healthy = quality_event(ti, 51, OrderFlowDataQuality::Healthy);
    assert_eq!(tx.send(healthy.clone()), SendOutcome::Delivered);
    expected.push(healthy);
    let reconnect = reconnect_event(ti, 52);
    assert_eq!(tx.send(reconnect.clone()), SendOutcome::Delivered);
    expected.push(reconnect);
    let discontinuous = Event::DepthDiscontinuous {
        stream: stream_d,
        time: UnixMs::new(101),
        depth: depth_with_bid(99.0),
        reason: crate::adapter::DepthDiscontinuityReason::Resynced,
    };
    assert_eq!(tx.send(discontinuous.clone()), SendOutcome::Delivered);
    expected.push(discontinuous);
    let connected = Event::Connected(Arc::from(vec![stream_d]));
    assert_eq!(tx.send(connected.clone()), SendOutcome::Delivered);
    expected.push(connected);

    assert_eq!(tx.stats(), EventQueueStats::default());
    let events = drain_events(&mut rx);
    assert_eq!(events.len(), expected.len());
    for (got, want) in events.iter().zip(expected.iter()) {
        assert_eq!(format!("{got:?}"), format!("{want:?}"));
    }
}

#[test]
fn unbounded_send_to_closed_channel_returns_closed() {
    let (mut tx, rx) = event_channel();
    drop(rx);
    let ti = ticker_info("AAAUSDT");
    assert_eq!(
        tx.send(quality_event(ti, 1, OrderFlowDataQuality::Gap)),
        SendOutcome::Closed
    );
    assert_eq!(tx.stats(), EventQueueStats::default());
}

#[tokio::test]
async fn unbounded_channel_stream_drop_aborts_session_task_and_io_handle() {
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
