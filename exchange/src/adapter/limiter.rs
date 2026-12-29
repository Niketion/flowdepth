use reqwest::Response;
use std::time::{Duration, Instant};

const MAX_RETRY_AFTER_SECS: u64 = 300;
const DEFAULT_TOO_MANY_REQUESTS_COOLDOWN_SECS: u64 = 60;
const DEFAULT_IP_BAN_COOLDOWN_SECS: u64 = 120;

fn unix_secs_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn utc_window_index(unix_secs: u64, refill_rate: Duration) -> u64 {
    unix_secs / refill_rate.as_secs().max(1)
}

fn retry_after_duration(status: reqwest::StatusCode, retry_after: Option<&str>) -> Duration {
    let fallback_secs = if status == reqwest::StatusCode::IM_A_TEAPOT {
        DEFAULT_IP_BAN_COOLDOWN_SECS
    } else {
        DEFAULT_TOO_MANY_REQUESTS_COOLDOWN_SECS
    };
    let seconds = retry_after
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(|seconds| seconds.clamp(1, MAX_RETRY_AFTER_SECS))
        .unwrap_or(fallback_secs);
    Duration::from_secs(seconds)
}

pub trait RateLimiter: Send + Sync {
    /// Prepare for a request with given weight. Returns wait time if needed
    fn prepare_request(&mut self, weight: usize) -> Option<Duration>;

    /// Update the limiter with response data (e.g., rate limit headers)
    fn update_from_response(&mut self, response: &Response, weight: usize);

    /// Account for a dispatched request that returned without a usable response.
    fn on_request_failed(&mut self, weight: usize);

    /// Check if response indicates rate limiting and should exit
    fn should_exit_on_response(&self, response: &Response) -> bool;
}

/// Limiter for a fixed window rate
pub struct FixedWindowBucket {
    max_tokens: usize,
    available_tokens: usize,
    last_refill: Instant,
    refill_rate: Duration,
}

impl FixedWindowBucket {
    pub fn new(max_tokens: usize, refill_rate: Duration) -> Self {
        Self {
            max_tokens,
            available_tokens: max_tokens,
            last_refill: Instant::now(),
            refill_rate,
        }
    }

    fn refill(&mut self) {
        if let Ok(current_time) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        {
            let now = Instant::now();
            let period_seconds = self.refill_rate.as_secs();
            let seconds_in_current_period = current_time.as_secs() % period_seconds;

            let elapsed = now.duration_since(self.last_refill);
            if elapsed >= self.refill_rate || seconds_in_current_period < 1 {
                self.available_tokens = self.max_tokens;
                self.last_refill = now;
            }
        }
    }

    pub fn calculate_wait_time(&mut self, tokens: usize) -> Option<Duration> {
        self.refill();

        if self.available_tokens >= tokens {
            return None;
        }

        let wait_time = self
            .refill_rate
            .saturating_sub(Instant::now().duration_since(self.last_refill));
        Some(wait_time)
    }

    pub fn consume_tokens(&mut self, tokens: usize) {
        self.refill();
        self.available_tokens -= tokens.min(self.available_tokens);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DynamicLimitReason {
    HeaderRate,
    FixedWindowRate,
}

/// Limiter that can be used when source reports the rate-limit usage
///
/// Can fallback to fixed window bucket
pub struct DynamicBucket {
    max_weight: usize,
    current_used_weight: usize,
    last_updated: Instant,
    last_window: u64,
    refill_rate: Duration,
    fallback_bucket: FixedWindowBucket,
}

impl DynamicBucket {
    pub fn new(max_weight: usize, refill_rate: Duration) -> Self {
        let now = Instant::now();
        Self {
            max_weight,
            current_used_weight: 0,
            last_updated: now,
            last_window: utc_window_index(unix_secs_now(), refill_rate),
            refill_rate,
            fallback_bucket: FixedWindowBucket::new(max_weight, refill_rate),
        }
    }

    pub fn update_weight(&mut self, new_weight: usize) {
        self.update_weight_at(new_weight, Instant::now(), unix_secs_now());
    }

    fn update_weight_at(&mut self, new_weight: usize, now: Instant, now_unix_secs: u64) {
        if new_weight > 0 {
            self.current_used_weight = new_weight;
            self.last_updated = now;
            self.last_window = utc_window_index(now_unix_secs, self.refill_rate);
        }
    }

    pub fn consume_fallback(&mut self, weight: usize) {
        self.fallback_bucket.consume_tokens(weight);
    }

    pub fn prepare_request(
        &mut self,
        weight: usize,
    ) -> (Option<Duration>, Option<DynamicLimitReason>) {
        self.prepare_request_at(weight, Instant::now(), unix_secs_now())
    }

    fn prepare_request_at(
        &mut self,
        weight: usize,
        now: Instant,
        now_unix_secs: u64,
    ) -> (Option<Duration>, Option<DynamicLimitReason>) {
        let elapsed = now.saturating_duration_since(self.last_updated);
        let window = utc_window_index(now_unix_secs, self.refill_rate);

        if window > self.last_window || elapsed >= self.refill_rate {
            self.current_used_weight = 0;
            self.last_window = window;
            self.last_updated = now;
            self.prepare_with_fallback(weight)
        } else if self.current_used_weight > 0 {
            self.prepare_with_header_data_at(weight, now_unix_secs)
        } else {
            self.prepare_with_fallback(weight)
        }
    }

    fn prepare_with_header_data_at(
        &self,
        weight: usize,
        now_unix_secs: u64,
    ) -> (Option<Duration>, Option<DynamicLimitReason>) {
        let available = self.max_weight.saturating_sub(self.current_used_weight);

        if available >= weight {
            return (None, None);
        }

        let period_seconds = self.refill_rate.as_secs().max(1);
        let seconds_in_period = now_unix_secs % period_seconds;
        let wait_time = Duration::from_secs(period_seconds - seconds_in_period)
            .saturating_add(Duration::from_millis(500));

        (Some(wait_time), Some(DynamicLimitReason::HeaderRate))
    }

    fn prepare_with_fallback(
        &mut self,
        weight: usize,
    ) -> (Option<Duration>, Option<DynamicLimitReason>) {
        match self.fallback_bucket.calculate_wait_time(weight) {
            None => (None, None),
            Some(wait_time) => (Some(wait_time), Some(DynamicLimitReason::FixedWindowRate)),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FixedWindowRateLimiterConfig {
    pub limit: usize,
    pub refill_rate: Duration,
    pub limiter_buffer_pct: f32,
    pub exit_status: reqwest::StatusCode,
}

impl FixedWindowRateLimiterConfig {
    pub fn new(
        limit: usize,
        refill_rate: Duration,
        limiter_buffer_pct: f32,
        exit_status: reqwest::StatusCode,
    ) -> Self {
        Self {
            limit,
            refill_rate,
            limiter_buffer_pct,
            exit_status,
        }
    }
}

pub struct FixedWindowRateLimiter {
    bucket: FixedWindowBucket,
    exit_status: reqwest::StatusCode,
}

impl FixedWindowRateLimiter {
    pub fn new(config: FixedWindowRateLimiterConfig) -> Self {
        let keep_ratio = (1.0 - config.limiter_buffer_pct).clamp(0.0, 1.0);
        let effective_limit = (config.limit as f32 * keep_ratio) as usize;

        Self {
            bucket: FixedWindowBucket::new(effective_limit, config.refill_rate),
            exit_status: config.exit_status,
        }
    }
}

impl RateLimiter for FixedWindowRateLimiter {
    fn prepare_request(&mut self, weight: usize) -> Option<Duration> {
        self.bucket.calculate_wait_time(weight)
    }

    fn update_from_response(&mut self, _response: &reqwest::Response, weight: usize) {
        self.bucket.consume_tokens(weight);
    }

    fn on_request_failed(&mut self, weight: usize) {
        self.bucket.consume_tokens(weight);
    }

    fn should_exit_on_response(&self, response: &reqwest::Response) -> bool {
        response.status() == self.exit_status
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DynamicRateLimiterConfig {
    pub max_weight: usize,
    pub refill_rate: Duration,
    pub limiter_buffer_pct: f32,
    pub used_weight_header: &'static str,
    pub exit_status: reqwest::StatusCode,
    pub extra_exit_status: Option<reqwest::StatusCode>,
}

impl DynamicRateLimiterConfig {
    pub fn new(
        max_weight: usize,
        refill_rate: Duration,
        limiter_buffer_pct: f32,
        used_weight_header: &'static str,
        exit_status: reqwest::StatusCode,
        extra_exit_status: Option<reqwest::StatusCode>,
    ) -> Self {
        Self {
            max_weight,
            refill_rate,
            limiter_buffer_pct,
            used_weight_header,
            exit_status,
            extra_exit_status,
        }
    }
}

pub struct HeaderDynamicRateLimiter {
    bucket: DynamicBucket,
    used_weight_header: &'static str,
    exit_status: reqwest::StatusCode,
    extra_exit_status: Option<reqwest::StatusCode>,
    cooldown_until: Option<Instant>,
}

impl HeaderDynamicRateLimiter {
    pub fn new(config: DynamicRateLimiterConfig) -> Self {
        let keep_ratio = (1.0 - config.limiter_buffer_pct).clamp(0.0, 1.0);
        let effective_limit = (config.max_weight as f32 * keep_ratio) as usize;

        Self {
            bucket: DynamicBucket::new(effective_limit, config.refill_rate),
            used_weight_header: config.used_weight_header,
            exit_status: config.exit_status,
            extra_exit_status: config.extra_exit_status,
            cooldown_until: None,
        }
    }

    fn apply_cooldown_at(
        &mut self,
        now: Instant,
        status: reqwest::StatusCode,
        retry_after: Option<&str>,
    ) {
        let duration = retry_after_duration(status, retry_after);
        let deadline = now + duration;
        self.cooldown_until = Some(
            self.cooldown_until
                .map_or(deadline, |existing| existing.max(deadline)),
        );
    }

    fn wait_with_cooldown(&self, bucket_wait: Option<Duration>, now: Instant) -> Option<Duration> {
        let cooldown_wait = self
            .cooldown_until
            .and_then(|until| until.checked_duration_since(now))
            .filter(|wait| !wait.is_zero());
        match (bucket_wait, cooldown_wait) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }
}

impl RateLimiter for HeaderDynamicRateLimiter {
    fn prepare_request(&mut self, weight: usize) -> Option<Duration> {
        let (wait_time, _reason) = self.bucket.prepare_request(weight);
        let now = Instant::now();
        if self.cooldown_until.is_some_and(|until| until <= now) {
            self.cooldown_until = None;
        }
        self.wait_with_cooldown(wait_time, now)
    }

    fn update_from_response(&mut self, response: &reqwest::Response, weight: usize) {
        if self.should_exit_on_response(response) {
            let retry_after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok());
            self.apply_cooldown_at(Instant::now(), response.status(), retry_after);
        }

        if let Some(header_value) = response
            .headers()
            .get(self.used_weight_header)
            .and_then(|h| h.to_str().ok())
            .and_then(|s| s.parse::<usize>().ok())
        {
            self.bucket.update_weight(header_value);
        } else {
            self.bucket.consume_fallback(weight);
        }
    }

    fn on_request_failed(&mut self, weight: usize) {
        self.bucket.consume_fallback(weight);
    }

    fn should_exit_on_response(&self, response: &reqwest::Response) -> bool {
        let status = response.status();
        status == self.exit_status || Some(status) == self.extra_exit_status
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DynamicBucket, DynamicLimitReason, DynamicRateLimiterConfig, FixedWindowBucket,
        FixedWindowRateLimiter, FixedWindowRateLimiterConfig, HeaderDynamicRateLimiter,
        RateLimiter, retry_after_duration,
    };
    use std::time::{Duration, Instant};

    const TEST_REFILL: Duration = Duration::from_secs(1_000_000_000_000);

    #[test]
    fn wait_check_does_not_consume_tokens() {
        let mut bucket = FixedWindowBucket::new(10, TEST_REFILL);
        assert!(bucket.calculate_wait_time(4).is_none());
        bucket.consume_tokens(4);
        assert!(bucket.calculate_wait_time(6).is_none());
        bucket.consume_tokens(6);
        assert!(bucket.calculate_wait_time(1).is_some());
    }

    #[test]
    fn failed_dispatch_consumes_fixed_window_tokens() {
        let mut limiter = FixedWindowRateLimiter::new(FixedWindowRateLimiterConfig::new(
            10,
            TEST_REFILL,
            0.0,
            reqwest::StatusCode::TOO_MANY_REQUESTS,
        ));
        assert!(limiter.prepare_request(4).is_none());
        limiter.on_request_failed(4);
        assert!(limiter.prepare_request(6).is_none());
        limiter.on_request_failed(6);
        assert!(limiter.prepare_request(1).is_some());
    }

    #[test]
    fn crossing_utc_window_clears_stale_used_weight() {
        let mut bucket = DynamicBucket::new(100, Duration::from_secs(60));
        let minute_start = (1_700_000_000u64 / 60) * 60;
        let before_boundary = minute_start + 55;
        let after_boundary = minute_start + 65;
        let t0 = Instant::now();
        bucket.update_weight_at(100, t0, before_boundary);
        assert_eq!(bucket.current_used_weight, 100);

        let (wait, reason) =
            bucket.prepare_request_at(10, t0 + Duration::from_secs(10), after_boundary);
        assert_eq!(bucket.current_used_weight, 0);
        assert_eq!(wait, None);
        assert_eq!(reason, None);
    }

    #[test]
    fn same_utc_window_reports_wait_until_next_boundary() {
        let mut bucket = DynamicBucket::new(100, Duration::from_secs(60));
        let minute_start = (1_700_000_000u64 / 60) * 60;
        let window_secs = minute_start + 5;
        let t0 = Instant::now();
        bucket.update_weight_at(100, t0, window_secs);

        let (wait, reason) =
            bucket.prepare_request_at(10, t0 + Duration::from_secs(1), window_secs + 1);
        assert_eq!(bucket.current_used_weight, 100);
        assert_eq!(
            wait,
            Some(Duration::from_secs(54) + Duration::from_millis(500))
        );
        assert_eq!(reason, Some(DynamicLimitReason::HeaderRate));
    }

    #[test]
    fn elapsed_refill_clears_stale_used_weight() {
        let mut bucket = DynamicBucket::new(100, Duration::from_secs(60));
        let minute_start = (1_700_000_000u64 / 60) * 60;
        let window_secs = minute_start + 5;
        let t0 = Instant::now();
        bucket.update_weight_at(100, t0, window_secs);

        let (wait, _) = bucket.prepare_request_at(10, t0 + Duration::from_secs(60), window_secs);
        assert_eq!(bucket.current_used_weight, 0);
        assert_eq!(wait, None);
    }

    #[test]
    fn retry_after_parser_uses_clamped_header_or_status_default() {
        use reqwest::StatusCode;
        assert_eq!(
            retry_after_duration(StatusCode::TOO_MANY_REQUESTS, Some("30")),
            Duration::from_secs(30)
        );
        assert_eq!(
            retry_after_duration(StatusCode::TOO_MANY_REQUESTS, Some("0")),
            Duration::from_secs(1)
        );
        assert_eq!(
            retry_after_duration(StatusCode::TOO_MANY_REQUESTS, Some("9999")),
            Duration::from_secs(300)
        );
        assert_eq!(
            retry_after_duration(StatusCode::TOO_MANY_REQUESTS, None),
            Duration::from_secs(60)
        );
        assert_eq!(
            retry_after_duration(StatusCode::TOO_MANY_REQUESTS, Some("invalid")),
            Duration::from_secs(60)
        );
        assert_eq!(
            retry_after_duration(StatusCode::IM_A_TEAPOT, None),
            Duration::from_secs(120)
        );
        assert_eq!(
            retry_after_duration(StatusCode::IM_A_TEAPOT, Some("-5")),
            Duration::from_secs(120)
        );
        assert_eq!(
            retry_after_duration(StatusCode::IM_A_TEAPOT, Some("15")),
            Duration::from_secs(15)
        );
    }

    #[test]
    fn cooldown_is_enforced_and_keeps_later_deadline() {
        let mut limiter = HeaderDynamicRateLimiter::new(DynamicRateLimiterConfig::new(
            100,
            Duration::from_secs(60),
            0.0,
            "x-mbx-used-weight-1m",
            reqwest::StatusCode::TOO_MANY_REQUESTS,
            Some(reqwest::StatusCode::IM_A_TEAPOT),
        ));
        let t0 = Instant::now();
        limiter.apply_cooldown_at(t0, reqwest::StatusCode::TOO_MANY_REQUESTS, Some("30"));
        assert_eq!(
            limiter.wait_with_cooldown(None, t0 + Duration::from_secs(5)),
            Some(Duration::from_secs(25))
        );
        assert_eq!(
            limiter.wait_with_cooldown(Some(Duration::from_secs(40)), t0 + Duration::from_secs(5)),
            Some(Duration::from_secs(40))
        );
        assert_eq!(
            limiter.wait_with_cooldown(Some(Duration::from_secs(10)), t0 + Duration::from_secs(5)),
            Some(Duration::from_secs(25))
        );

        // An IP-ban (418) fallback of 120s extends the existing deadline.
        limiter.apply_cooldown_at(
            t0 + Duration::from_secs(10),
            reqwest::StatusCode::IM_A_TEAPOT,
            None,
        );
        assert_eq!(
            limiter.wait_with_cooldown(None, t0 + Duration::from_secs(10)),
            Some(Duration::from_secs(120))
        );

        // A shorter later response does not shorten the active deadline.
        limiter.apply_cooldown_at(
            t0 + Duration::from_secs(20),
            reqwest::StatusCode::TOO_MANY_REQUESTS,
            Some("1"),
        );
        assert_eq!(
            limiter.wait_with_cooldown(None, t0 + Duration::from_secs(20)),
            Some(Duration::from_secs(110))
        );
        assert_eq!(
            limiter.wait_with_cooldown(None, t0 + Duration::from_secs(130)),
            None
        );
    }
}
