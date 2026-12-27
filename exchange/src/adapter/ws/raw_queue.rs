//! Bounded and unbounded raw WebSocket frame channels.
//!
//! The default build bounds the queue by slot count and byte capacity, with
//! explicit backpressure. With `feature = "unbounded-channel"`, frames pass
//! through an unbounded FIFO channel.

#[cfg(not(feature = "unbounded-channel"))]
use super::event_queue::lock_unpoisoned;
#[cfg(feature = "unbounded-channel")]
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender};
#[cfg(not(feature = "unbounded-channel"))]
use std::sync::Arc;
use std::time::Duration;

/// Maximum number of raw WebSocket frames buffered between the transport I/O
/// task and the adapter session when the `unbounded-channel` feature is off.
pub(super) const RAW_FRAME_QUEUE_CAPACITY: usize = 512;
/// Optional byte cap for the bounded raw frame queue; prevents a few very large
/// frames from using excessive memory even when the slot count is below the cap.
pub(super) const RAW_FRAME_QUEUE_BYTE_CAPACITY: usize = 8 * 1024 * 1024;
/// Maximum time the transport waits for raw-frame queue space while it keeps
/// servicing heartbeats. Sustained backpressure ends the connection with an
/// explicit error so the session reconnects and backfills.
pub(super) const RAW_FRAME_BACKPRESSURE_TIMEOUT: Duration = Duration::from_secs(2);
pub(super) const RAW_FRAME_BACKPRESSURE_ERROR: &str =
    "WebSocket raw frame queue overflow (backpressure)";

pub(super) type RawFrame = Result<Vec<u8>, String>;

#[derive(Debug)]
#[cfg_attr(feature = "unbounded-channel", allow(dead_code))]
pub(super) enum RawTrySend {
    Sent,
    Full(RawFrame),
    Closed,
}

pub(super) fn raw_frame_len(frame: &RawFrame) -> usize {
    match frame {
        Ok(bytes) => bytes.len(),
        Err(reason) => reason.len(),
    }
}

#[cfg(not(feature = "unbounded-channel"))]
struct RawFrameQueueState {
    queue: std::collections::VecDeque<RawFrame>,
    queued_bytes: usize,
    slot_capacity: usize,
    byte_capacity: usize,
    sender_closed: bool,
    receiver_closed: bool,
    failed: bool,
    fatal_error: Option<String>,
    receiver_waker: Option<std::task::Waker>,
    capacity_waker: Option<std::task::Waker>,
}

#[cfg(not(feature = "unbounded-channel"))]
pub(super) struct RawFrameSender {
    shared: Arc<std::sync::Mutex<RawFrameQueueState>>,
}

#[cfg(not(feature = "unbounded-channel"))]
pub(super) struct RawFrameReceiver {
    shared: Arc<std::sync::Mutex<RawFrameQueueState>>,
}

#[cfg(not(feature = "unbounded-channel"))]
impl RawFrameSender {
    pub(super) fn try_send(&mut self, frame: RawFrame) -> RawTrySend {
        let mut state = lock_unpoisoned(&self.shared);
        if state.failed || state.receiver_closed {
            return RawTrySend::Closed;
        }
        let bytes = raw_frame_len(&frame);
        if state.queue.len() >= state.slot_capacity
            || (!state.queue.is_empty()
                && state.queued_bytes.saturating_add(bytes) > state.byte_capacity)
        {
            return RawTrySend::Full(frame);
        }
        state.queue.push_back(frame);
        state.queued_bytes = state.queued_bytes.saturating_add(bytes);
        let waker = state.receiver_waker.take();
        drop(state);
        if let Some(waker) = waker {
            waker.wake();
        }
        RawTrySend::Sent
    }

    fn poll_ready(
        &mut self,
        cx: &mut std::task::Context<'_>,
        frame_len: usize,
    ) -> std::task::Poll<Result<(), ()>> {
        let mut state = lock_unpoisoned(&self.shared);
        if state.failed || state.receiver_closed {
            return std::task::Poll::Ready(Err(()));
        }
        if state.queue.len() < state.slot_capacity
            && (state.queue.is_empty()
                || state.queued_bytes.saturating_add(frame_len) <= state.byte_capacity)
        {
            return std::task::Poll::Ready(Ok(()));
        }
        state.capacity_waker = Some(cx.waker().clone());
        std::task::Poll::Pending
    }

    pub(super) fn wait_ready(
        &mut self,
        frame_len: usize,
    ) -> impl std::future::Future<Output = Result<(), ()>> + '_ {
        std::future::poll_fn(move |cx| self.poll_ready(cx, frame_len))
    }

    pub(super) fn force_fail(&mut self, reason: String) {
        let (receiver_waker, capacity_waker) = {
            let mut state = lock_unpoisoned(&self.shared);
            if state.failed || state.receiver_closed {
                return;
            }
            state.queue.clear();
            state.queued_bytes = 0;
            state.failed = true;
            state.fatal_error = Some(reason);
            (state.receiver_waker.take(), state.capacity_waker.take())
        };
        if let Some(waker) = receiver_waker {
            waker.wake();
        }
        if let Some(waker) = capacity_waker {
            waker.wake();
        }
    }

    pub(super) fn emit_error(&mut self, reason: String) {
        match self.try_send(Err(reason)) {
            RawTrySend::Sent | RawTrySend::Closed => {}
            RawTrySend::Full(Err(reason)) => self.force_fail(reason),
            RawTrySend::Full(Ok(_)) => {}
        }
    }
}

#[cfg(not(feature = "unbounded-channel"))]
impl Drop for RawFrameSender {
    fn drop(&mut self) {
        let waker = {
            let mut state = lock_unpoisoned(&self.shared);
            state.sender_closed = true;
            state.receiver_waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

#[cfg(not(feature = "unbounded-channel"))]
impl RawFrameReceiver {
    pub(super) fn try_recv(&mut self) -> Option<RawFrame> {
        let (item, capacity_waker) = {
            let mut state = lock_unpoisoned(&self.shared);
            if let Some(reason) = state.fatal_error.take() {
                return Some(Err(reason));
            }
            let item = state.queue.pop_front().inspect(|frame| {
                let bytes = raw_frame_len(frame);
                state.queued_bytes = state.queued_bytes.saturating_sub(bytes);
            });
            let capacity_waker = if item.is_some() {
                state.capacity_waker.take()
            } else {
                None
            };
            (item, capacity_waker)
        };
        if let Some(waker) = capacity_waker {
            waker.wake();
        }
        item
    }
}

#[cfg(not(feature = "unbounded-channel"))]
impl futures::Stream for RawFrameReceiver {
    type Item = RawFrame;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        let (item, capacity_waker, register_waker) = {
            let mut state = lock_unpoisoned(&self.shared);
            if let Some(reason) = state.fatal_error.take() {
                return std::task::Poll::Ready(Some(Err(reason)));
            }
            let item = state.queue.pop_front().inspect(|frame| {
                let bytes = raw_frame_len(frame);
                state.queued_bytes = state.queued_bytes.saturating_sub(bytes);
            });
            if item.is_some() {
                (item, state.capacity_waker.take(), false)
            } else if state.failed || state.sender_closed {
                (None, None, false)
            } else {
                (None, None, true)
            }
        };
        if let Some(waker) = capacity_waker {
            waker.wake();
        }
        if register_waker {
            let mut state = lock_unpoisoned(&self.shared);
            if state.fatal_error.is_some()
                || !state.queue.is_empty()
                || state.failed
                || state.sender_closed
            {
                drop(state);
                return self.poll_next(cx);
            }
            state.receiver_waker = Some(cx.waker().clone());
            return std::task::Poll::Pending;
        }
        std::task::Poll::Ready(item)
    }
}

#[cfg(not(feature = "unbounded-channel"))]
impl Drop for RawFrameReceiver {
    fn drop(&mut self) {
        let waker = {
            let mut state = lock_unpoisoned(&self.shared);
            state.receiver_closed = true;
            state.capacity_waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

#[cfg(feature = "unbounded-channel")]
pub(super) struct RawFrameSender {
    inner: UnboundedSender<RawFrame>,
}

#[cfg(feature = "unbounded-channel")]
pub(super) struct RawFrameReceiver {
    inner: UnboundedReceiver<RawFrame>,
}

#[cfg(feature = "unbounded-channel")]
impl RawFrameSender {
    pub(super) fn try_send(&mut self, frame: RawFrame) -> RawTrySend {
        match self.inner.unbounded_send(frame) {
            Ok(()) => RawTrySend::Sent,
            Err(_) => RawTrySend::Closed,
        }
    }

    pub(super) fn wait_ready(
        &mut self,
        _frame_len: usize,
    ) -> impl std::future::Future<Output = Result<(), ()>> + '_ {
        std::future::ready(Ok(()))
    }

    pub(super) fn force_fail(&mut self, reason: String) {
        let _ = self.inner.unbounded_send(Err(reason));
    }

    pub(super) fn emit_error(&mut self, reason: String) {
        let _ = self.inner.unbounded_send(Err(reason));
    }
}

#[cfg(feature = "unbounded-channel")]
impl RawFrameReceiver {
    pub(super) fn try_recv(&mut self) -> Option<RawFrame> {
        self.inner.try_recv().ok()
    }
}

#[cfg(feature = "unbounded-channel")]
impl futures::Stream for RawFrameReceiver {
    type Item = RawFrame;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        std::pin::Pin::new(&mut self.get_mut().inner).poll_next(cx)
    }
}

pub(super) fn raw_frame_channel(
    _capacity: usize,
    _byte_capacity: usize,
) -> (RawFrameSender, RawFrameReceiver) {
    #[cfg(not(feature = "unbounded-channel"))]
    {
        let shared = Arc::new(std::sync::Mutex::new(RawFrameQueueState {
            queue: std::collections::VecDeque::new(),
            queued_bytes: 0,
            slot_capacity: _capacity,
            byte_capacity: _byte_capacity,
            sender_closed: false,
            receiver_closed: false,
            failed: false,
            fatal_error: None,
            receiver_waker: None,
            capacity_waker: None,
        }));
        (
            RawFrameSender {
                shared: Arc::clone(&shared),
            },
            RawFrameReceiver { shared },
        )
    }
    #[cfg(feature = "unbounded-channel")]
    {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        (RawFrameSender { inner: tx }, RawFrameReceiver { inner: rx })
    }
}
