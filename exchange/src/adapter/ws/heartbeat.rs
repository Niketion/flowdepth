//! Pure time-based WebSocket heartbeat policies and state machine.

use std::time::Duration;
use tokio::time::Instant;

pub(super) const HEARTBEAT_SEND_FAILED_REASON: &str = "Failed to send heartbeat ping";
pub(super) const HEARTBEAT_PONG_FAILED_REASON: &str = "Failed to reply pong";
pub(super) const HEARTBEAT_TIMEOUT_REASON: &str = "Heartbeat timeout (no websocket activity)";

/// Wire representation for an outbound heartbeat payload.
#[derive(Clone, Copy, Debug)]
pub(crate) enum PingPayload {
    /// An application-level text message.
    Text(&'static [u8]),
}

/// Transport-level keepalive strategy for a WebSocket adapter.
///
/// Activity is recorded for every complete inbound frame, including control
/// frames. The policy determines when the connection sends a heartbeat and
/// when a lack of inbound activity is treated as a dead connection.
#[derive(Clone, Copy, Debug)]
pub(in crate::adapter) enum HeartbeatPolicy {
    /// Send an application or control ping at a fixed cadence.
    ///
    /// The next ping is scheduled after the previous write succeeds. The
    /// connection is closed when no complete inbound frame arrives within
    /// `silence_timeout`.
    PeriodicClientPing {
        ping: PingPayload,
        every: Duration,
        silence_timeout: Duration,
    },
    /// Send one application-level ping after inbound traffic has been idle.
    ///
    /// A complete inbound frame returns the policy to idle monitoring. After
    /// a ping is written, the connection waits `response_timeout` for any
    /// complete inbound frame before closing.
    PingAfterIdle {
        ping: PingPayload,
        idle_for: Duration,
        response_timeout: Duration,
    },
    /// Rely on protocol-level pings sent by the server.
    ///
    /// The transport still replies to incoming WebSocket Ping frames, but it
    /// never sends a proactive heartbeat.
    ServerDriven { silence_timeout: Duration },
}

impl HeartbeatPolicy {
    /// Creates a [`PeriodicClientPing`](HeartbeatPolicy::PeriodicClientPing) policy
    /// that sends an application-level text ping.
    pub(in crate::adapter) const fn periodic_text(
        payload: &'static [u8],
        every: Duration,
        silence_timeout: Duration,
    ) -> Self {
        Self::PeriodicClientPing {
            ping: PingPayload::Text(payload),
            every,
            silence_timeout,
        }
    }

    /// Creates a [`PingAfterIdle`](HeartbeatPolicy::PingAfterIdle) policy
    /// that sends an application-level text ping.
    pub(in crate::adapter) const fn ping_after_idle_text(
        payload: &'static [u8],
        idle_for: Duration,
        response_timeout: Duration,
    ) -> Self {
        Self::PingAfterIdle {
            ping: PingPayload::Text(payload),
            idle_for,
            response_timeout,
        }
    }

    /// Creates a [`ServerDriven`](HeartbeatPolicy::ServerDriven) policy
    /// that only observes server-driven activity.
    pub(in crate::adapter) const fn server_driven(silence_timeout: Duration) -> Self {
        Self::ServerDriven { silence_timeout }
    }
}

enum HeartbeatState {
    Periodic { next_ping: Instant },
    IdleMonitoring,
    IdleAwaitingResponse { deadline: Instant },
    ServerDriven,
}

pub(super) enum HeartbeatAction {
    SendPing(PingPayload),
    Timeout,
    Wait,
}

pub(super) struct WsHeartbeat {
    policy: HeartbeatPolicy,
    last_activity: Instant,
    state: HeartbeatState,
}

impl WsHeartbeat {
    pub(super) fn new(policy: HeartbeatPolicy, now: Instant) -> Self {
        let state = match policy {
            HeartbeatPolicy::PeriodicClientPing { every, .. } => HeartbeatState::Periodic {
                next_ping: now + every,
            },
            HeartbeatPolicy::PingAfterIdle { .. } => HeartbeatState::IdleMonitoring,
            HeartbeatPolicy::ServerDriven { .. } => HeartbeatState::ServerDriven,
        };

        Self {
            policy,
            last_activity: now,
            state,
        }
    }

    pub(super) fn next_deadline(&self) -> Instant {
        match (self.policy, &self.state) {
            (
                HeartbeatPolicy::PeriodicClientPing {
                    silence_timeout, ..
                },
                HeartbeatState::Periodic { next_ping },
            ) => (self.last_activity + silence_timeout).min(*next_ping),
            (HeartbeatPolicy::PingAfterIdle { idle_for, .. }, HeartbeatState::IdleMonitoring) => {
                self.last_activity + idle_for
            }
            (
                HeartbeatPolicy::PingAfterIdle { .. },
                HeartbeatState::IdleAwaitingResponse { deadline },
            ) => *deadline,
            (HeartbeatPolicy::ServerDriven { silence_timeout }, HeartbeatState::ServerDriven) => {
                self.last_activity + silence_timeout
            }
            (
                HeartbeatPolicy::PeriodicClientPing {
                    silence_timeout, ..
                },
                _,
            ) => self.last_activity + silence_timeout,
            (HeartbeatPolicy::PingAfterIdle { idle_for, .. }, _) => self.last_activity + idle_for,
            (HeartbeatPolicy::ServerDriven { silence_timeout }, _) => {
                self.last_activity + silence_timeout
            }
        }
    }

    pub(super) fn deadline_action(&self, now: Instant) -> HeartbeatAction {
        match (self.policy, &self.state) {
            (
                HeartbeatPolicy::PeriodicClientPing {
                    ping,
                    silence_timeout,
                    ..
                },
                HeartbeatState::Periodic { next_ping },
            ) => {
                if now >= self.last_activity + silence_timeout {
                    HeartbeatAction::Timeout
                } else if now >= *next_ping {
                    HeartbeatAction::SendPing(ping)
                } else {
                    HeartbeatAction::Wait
                }
            }
            (
                HeartbeatPolicy::PingAfterIdle { ping, idle_for, .. },
                HeartbeatState::IdleMonitoring,
            ) => {
                if now >= self.last_activity + idle_for {
                    HeartbeatAction::SendPing(ping)
                } else {
                    HeartbeatAction::Wait
                }
            }
            (
                HeartbeatPolicy::PingAfterIdle { .. },
                HeartbeatState::IdleAwaitingResponse { deadline },
            ) => {
                if now >= *deadline {
                    HeartbeatAction::Timeout
                } else {
                    HeartbeatAction::Wait
                }
            }
            (HeartbeatPolicy::ServerDriven { silence_timeout }, HeartbeatState::ServerDriven) => {
                if now >= self.last_activity + silence_timeout {
                    HeartbeatAction::Timeout
                } else {
                    HeartbeatAction::Wait
                }
            }
            _ => HeartbeatAction::Wait,
        }
    }

    pub(super) fn mark_activity(&mut self, now: Instant) {
        self.last_activity = now;
        if matches!(self.state, HeartbeatState::IdleAwaitingResponse { .. }) {
            self.state = HeartbeatState::IdleMonitoring;
        }
    }

    pub(super) fn record_ping_sent(&mut self, now: Instant) {
        match (self.policy, &self.state) {
            (
                HeartbeatPolicy::PeriodicClientPing { every, .. },
                HeartbeatState::Periodic { .. },
            ) => {
                self.state = HeartbeatState::Periodic {
                    next_ping: now + every,
                };
            }
            (
                HeartbeatPolicy::PingAfterIdle {
                    response_timeout, ..
                },
                HeartbeatState::IdleMonitoring,
            ) => {
                self.state = HeartbeatState::IdleAwaitingResponse {
                    deadline: now + response_timeout,
                };
            }
            _ => {}
        }
    }
}
