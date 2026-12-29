//! Logical request retry policy, budget accounting, `Retry-After` parsing,
//! and deterministic jitter helpers for gateway recovery.

use std::fmt;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use openagent_protocol::ProviderSourceKind;
use ring::rand::{SecureRandom, SystemRandom};

/// Hard upper bound on outbound attempts per logical request.
#[cfg_attr(not(test), allow(dead_code))]
pub const MAX_TOTAL_ATTEMPTS_CAP: u32 = 6;
/// Hard upper bound on BYOK transport retries per logical request.
#[cfg_attr(not(test), allow(dead_code))]
pub const MAX_BYOK_TRANSPORT_RETRIES: u32 = 2;
/// Default maximum outbound attempts per logical request.
pub const DEFAULT_MAX_TOTAL_ATTEMPTS: u32 = 4;
/// Default transport retries for self-hosted gateways (`D2`).
pub const DEFAULT_SELF_HOSTED_GATEWAY_TRANSPORT_RETRIES: u32 = 0;
/// Default transport retries for direct BYOK providers (`D2`).
pub const DEFAULT_BYOK_TRANSPORT_RETRIES: u32 = 2;
/// Default maximum server `Retry-After` wait honored before declining retry.
pub const DEFAULT_MAX_RETRY_AFTER: Duration = Duration::from_secs(30);
/// Default base exponential backoff delay.
pub const DEFAULT_BASE_BACKOFF: Duration = Duration::from_millis(500);
/// Default maximum exponential backoff delay.
pub const DEFAULT_MAX_BACKOFF: Duration = Duration::from_secs(8);

const MAX_RETRY_AFTER_HEADER_LEN: usize = 128;
const MAX_PARSEABLE_RETRY_AFTER_SECS: u64 = 86_400 * 365;
const IMF_FIXDATE_LEN: usize = 29;
const WEEKDAYS: [&[u8]; 7] = [b"Mon", b"Tue", b"Wed", b"Thu", b"Fri", b"Sat", b"Sun"];
const MONTHS: [&[u8]; 12] = [
    b"Jan", b"Feb", b"Mar", b"Apr", b"May", b"Jun", b"Jul", b"Aug", b"Sep", b"Oct", b"Nov", b"Dec",
];

/// Validation error returned by [`LogicalRequestPolicy::new`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub enum PolicyConfigError {
    /// `max_total_attempts` was `0` or exceeded [`MAX_TOTAL_ATTEMPTS_CAP`].
    InvalidMaxTotalAttempts(u32),
    /// `byok_transport_retries` exceeded [`MAX_BYOK_TRANSPORT_RETRIES`].
    ByokRetriesExceedLimit(u32),
    /// A transport retry setting (`field`, `value`) exceeded `max_total_attempts`.
    TransportRetriesExceedTotalAttempts(&'static str, u32, u32),
    /// `base_backoff` exceeded `max_backoff`.
    InvalidBackoffRange(Duration, Duration),
}

impl fmt::Display for PolicyConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMaxTotalAttempts(v) => {
                write!(
                    f,
                    "max_total_attempts {v} must be in 1..={MAX_TOTAL_ATTEMPTS_CAP}"
                )
            }
            Self::ByokRetriesExceedLimit(v) => {
                write!(
                    f,
                    "byok_transport_retries {v} exceeds {MAX_BYOK_TRANSPORT_RETRIES}"
                )
            }
            Self::TransportRetriesExceedTotalAttempts(field, v, max) => {
                write!(f, "{field} {v} exceeds max_total_attempts {max}")
            }
            Self::InvalidBackoffRange(base, max) => {
                write!(f, "base_backoff {base:?} exceeds max_backoff {max:?}")
            }
        }
    }
}

impl std::error::Error for PolicyConfigError {}

/// Validated retry and backoff policy scoped to a single logical request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogicalRequestPolicy {
    max_total_attempts: u32,
    self_hosted_gateway_transport_retries: u32,
    byok_transport_retries: u32,
    max_retry_after: Duration,
    base_backoff: Duration,
    max_backoff: Duration,
}

impl Default for LogicalRequestPolicy {
    fn default() -> Self {
        Self {
            max_total_attempts: DEFAULT_MAX_TOTAL_ATTEMPTS,
            self_hosted_gateway_transport_retries: DEFAULT_SELF_HOSTED_GATEWAY_TRANSPORT_RETRIES,
            byok_transport_retries: DEFAULT_BYOK_TRANSPORT_RETRIES,
            max_retry_after: DEFAULT_MAX_RETRY_AFTER,
            base_backoff: DEFAULT_BASE_BACKOFF,
            max_backoff: DEFAULT_MAX_BACKOFF,
        }
    }
}

impl LogicalRequestPolicy {
    /// Validates and constructs a new [`LogicalRequestPolicy`].
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new(
        max_total_attempts: u32,
        self_hosted_gateway_transport_retries: u32,
        byok_transport_retries: u32,
        max_retry_after: Duration,
        base_backoff: Duration,
        max_backoff: Duration,
    ) -> Result<Self, PolicyConfigError> {
        if max_total_attempts == 0 || max_total_attempts > MAX_TOTAL_ATTEMPTS_CAP {
            return Err(PolicyConfigError::InvalidMaxTotalAttempts(
                max_total_attempts,
            ));
        }
        if byok_transport_retries > MAX_BYOK_TRANSPORT_RETRIES {
            return Err(PolicyConfigError::ByokRetriesExceedLimit(
                byok_transport_retries,
            ));
        }
        if self_hosted_gateway_transport_retries > max_total_attempts {
            return Err(PolicyConfigError::TransportRetriesExceedTotalAttempts(
                "self_hosted_gateway_transport_retries",
                self_hosted_gateway_transport_retries,
                max_total_attempts,
            ));
        }
        if byok_transport_retries > max_total_attempts {
            return Err(PolicyConfigError::TransportRetriesExceedTotalAttempts(
                "byok_transport_retries",
                byok_transport_retries,
                max_total_attempts,
            ));
        }
        if base_backoff > max_backoff {
            return Err(PolicyConfigError::InvalidBackoffRange(
                base_backoff,
                max_backoff,
            ));
        }
        Ok(Self {
            max_total_attempts,
            self_hosted_gateway_transport_retries,
            byok_transport_retries,
            max_retry_after,
            base_backoff,
            max_backoff,
        })
    }

    /// Maximum outbound attempts allowed for the logical request.
    #[allow(dead_code)] // Accessor retained for Task 4.9/4.11 diagnostics and policy inspection.
    pub const fn max_total_attempts(&self) -> u32 {
        self.max_total_attempts
    }
    /// Maximum transport retries for self-hosted gateways.
    #[allow(dead_code)] // Accessor retained for Task 4.9/4.11 diagnostics and policy inspection.
    pub const fn self_hosted_gateway_transport_retries(&self) -> u32 {
        self.self_hosted_gateway_transport_retries
    }
    /// Maximum transport retries for direct BYOK providers.
    #[allow(dead_code)] // Accessor retained for Task 4.9/4.11 diagnostics and policy inspection.
    pub const fn byok_transport_retries(&self) -> u32 {
        self.byok_transport_retries
    }
    /// Maximum wait honored for a server `Retry-After` delay.
    #[allow(dead_code)] // Accessor retained for Task 4.9/4.11 diagnostics and policy inspection.
    pub const fn max_retry_after(&self) -> Duration {
        self.max_retry_after
    }
    /// Base exponential backoff delay.
    #[allow(dead_code)] // Accessor retained for Task 4.9/4.11 diagnostics and policy inspection.
    pub const fn base_backoff(&self) -> Duration {
        self.base_backoff
    }
    /// Maximum exponential backoff delay.
    #[allow(dead_code)] // Accessor retained for Task 4.9/4.11 diagnostics and policy inspection.
    pub const fn max_backoff(&self) -> Duration {
        self.max_backoff
    }

    /// Returns the transport retry limit for the given [`ProviderSourceKind`].
    pub const fn transport_retry_limit(&self, source_kind: ProviderSourceKind) -> u32 {
        match source_kind {
            ProviderSourceKind::SelfHostedGateway | ProviderSourceKind::ManagedBackend => {
                self.self_hosted_gateway_transport_retries
            }
            ProviderSourceKind::Byok => self.byok_transport_retries,
            _ => 0,
        }
    }
}

/// Error returned when a logical request has no remaining outbound attempts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BudgetExhausted {
    /// Number of attempts already consumed.
    pub attempts_used: u32,
    /// Hard attempt ceiling for the logical request.
    pub max_total_attempts: u32,
}

impl fmt::Display for BudgetExhausted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "logical request budget exhausted ({}/{})",
            self.attempts_used, self.max_total_attempts
        )
    }
}

impl std::error::Error for BudgetExhausted {}

/// Mutable attempt and recovery accounting for one logical request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogicalRequestBudget {
    /// Total outbound attempts consumed so far.
    pub attempts_used: u32,
    /// Maximum outbound attempts allowed.
    pub max_total_attempts: u32,
    /// Transport retries consumed so far.
    pub transport_retries_used: u32,
    /// Compaction resends consumed so far.
    pub compactions_used: u32,
    /// Schema-strip recovery resends consumed so far.
    pub schema_recoveries_used: u32,
    /// Cross-target fallbacks consumed so far.
    pub fallbacks_used: u32,
}

impl LogicalRequestBudget {
    /// Initializes a fresh budget from a validated [`LogicalRequestPolicy`].
    pub const fn new(policy: &LogicalRequestPolicy) -> Self {
        Self {
            attempts_used: 0,
            max_total_attempts: policy.max_total_attempts,
            transport_retries_used: 0,
            compactions_used: 0,
            schema_recoveries_used: 0,
            fallbacks_used: 0,
        }
    }
    /// Returns `true` when at least one outbound attempt remains.
    pub const fn can_attempt(&self) -> bool {
        self.attempts_used < self.max_total_attempts
    }
    /// Returns the number of outbound attempts still available.
    #[cfg_attr(not(test), allow(dead_code))]
    pub const fn remaining_attempts(&self) -> u32 {
        self.max_total_attempts.saturating_sub(self.attempts_used)
    }
    /// Consumes one outbound attempt, returning the 1-based attempt number.
    pub fn try_consume_attempt(&mut self) -> Result<u32, BudgetExhausted> {
        if !self.can_attempt() {
            return Err(BudgetExhausted {
                attempts_used: self.attempts_used,
                max_total_attempts: self.max_total_attempts,
            });
        }
        self.attempts_used += 1;
        Ok(self.attempts_used)
    }
}

/// Injectable time source for `Retry-After` parsing and deadline tracking.
pub trait Clock: Send + Sync {
    /// Current wall-clock time.
    fn now_system(&self) -> SystemTime;
    /// Current monotonic instant.
    fn now_instant(&self) -> Instant;
}

/// Default [`Clock`] backed by the operating system.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_system(&self) -> SystemTime {
        SystemTime::now()
    }
    fn now_instant(&self) -> Instant {
        Instant::now()
    }
}

/// Injectable jitter source producing ratios clamped to `0.0..=1.0`.
pub trait JitterSource: Send + Sync {
    /// Returns a jitter ratio in `0.0..=1.0`.
    fn next_ratio(&self) -> f64;
}

/// Default [`JitterSource`] backed by `ring::rand::SystemRandom`.
#[derive(Clone, Copy, Debug, Default)]
pub struct RingJitterSource;

impl JitterSource for RingJitterSource {
    fn next_ratio(&self) -> f64 {
        let mut bytes = [0_u8; 4];
        if SystemRandom::new().fill(&mut bytes).is_err() {
            return 0.5;
        }
        f64::from(u32::from_le_bytes(bytes)) / f64::from(u32::MAX)
    }
}

/// Decision returned by [`compute_retry_delay`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryDelayDecision {
    /// Wait for the specified delay before sending the next attempt.
    Wait(Duration),
    /// Decline retrying because the required delay exceeds policy or deadline.
    DeclineRetry,
}

/// Parses HTTP `Retry-After` header values into a relative delay.
///
/// Accepts strict ASCII delay-seconds and RFC 9110 IMF-fixdate timestamps.
/// Rejects conflicting duplicates, non-ASCII, overly long values, signed
/// integers, overflowed values, RFC 850, and ANSI C `asctime()` dates.
pub fn parse_retry_after(raw_values: &[&str], now: SystemTime) -> Option<Duration> {
    let first = raw_values.first()?;
    if !first.is_ascii() || first.len() > MAX_RETRY_AFTER_HEADER_LEN {
        return None;
    }
    let trimmed = first.trim_ascii();
    if trimmed.is_empty() {
        return None;
    }
    for v in &raw_values[1..] {
        if !v.is_ascii() || v.len() > MAX_RETRY_AFTER_HEADER_LEN || v.trim_ascii() != trimmed {
            return None;
        }
    }
    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        let secs = parse_ascii_u64(trimmed.as_bytes())?;
        return (secs <= MAX_PARSEABLE_RETRY_AFTER_SECS).then(|| Duration::from_secs(secs));
    }
    parse_imf_fixdate(trimmed.as_bytes(), now)
}

fn parse_ascii_u64(bytes: &[u8]) -> Option<u64> {
    let mut value = 0_u64;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u64::from(b - b'0'))?;
    }
    Some(value)
}

fn days_from_civil(year: u32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    era * 146_097 + (yoe * 365 + yoe / 4 - yoe / 100 + doy) - 719_468
}

fn parse_imf_fixdate(bytes: &[u8], now: SystemTime) -> Option<Duration> {
    if bytes.len() != IMF_FIXDATE_LEN
        || (bytes[3], bytes[4], bytes[7], bytes[11], bytes[16]) != (b',', b' ', b' ', b' ', b' ')
        || (bytes[19], bytes[22], bytes[25]) != (b':', b':', b' ')
        || &bytes[26..29] != b"GMT"
    {
        return None;
    }
    let weekday = i64::try_from(WEEKDAYS.iter().position(|&w| w == &bytes[0..3])?).ok()?;
    let day = u32::try_from(parse_ascii_u64(&bytes[5..7])?).ok()?;
    let month = u32::try_from(MONTHS.iter().position(|&m| m == &bytes[8..11])?).ok()? + 1;
    let year = u32::try_from(parse_ascii_u64(&bytes[12..16])?).ok()?;
    let hour = u32::try_from(parse_ascii_u64(&bytes[17..19])?).ok()?;
    let minute = u32::try_from(parse_ascii_u64(&bytes[20..22])?).ok()?;
    let second = u32::try_from(parse_ascii_u64(&bytes[23..25])?).ok()?;
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        _ => 28,
    };
    if year < 1970 || day == 0 || day > max_day || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    if (days + 3).rem_euclid(7) != weekday {
        return None;
    }
    let secs_in_day = i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second);
    let epoch_secs = u64::try_from(days.checked_mul(86_400)?.checked_add(secs_in_day)?).ok()?;
    let target = UNIX_EPOCH.checked_add(Duration::from_secs(epoch_secs))?;
    Some(target.duration_since(now).unwrap_or(Duration::ZERO))
}

/// Computes whether to wait or decline retrying from policy, server hint,
/// remaining deadline, and jitter.
///
/// Server `Retry-After` is a strict minimum delay and is never clamped down.
pub fn compute_retry_delay(
    policy: &LogicalRequestPolicy,
    attempt: u32,
    server_retry_after: Option<Duration>,
    remaining_deadline: Duration,
    jitter: &dyn JitterSource,
) -> RetryDelayDecision {
    let mut base = policy.base_backoff.min(policy.max_backoff);
    if !base.is_zero() {
        for _ in 0..attempt.saturating_sub(1) {
            base = base.saturating_mul(2).min(policy.max_backoff);
            if base == policy.max_backoff {
                break;
            }
        }
    }
    let raw = jitter.next_ratio();
    let ratio = if raw.is_finite() {
        raw.clamp(0.0, 1.0)
    } else {
        0.5
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let factor = 500_u128 + (ratio * 500.0).round() as u128;
    let local = Duration::from_nanos(
        u64::try_from(base.as_nanos().saturating_mul(factor) / 1000).unwrap_or(u64::MAX),
    );

    if let Some(server) = server_retry_after {
        if server > policy.max_retry_after || server >= remaining_deadline {
            return RetryDelayDecision::DeclineRetry;
        }
        let chosen =
            if local > server && local < remaining_deadline && local <= policy.max_retry_after {
                local
            } else {
                server
            };
        return RetryDelayDecision::Wait(chosen);
    }
    if local >= remaining_deadline {
        return RetryDelayDecision::DeclineRetry;
    }
    RetryDelayDecision::Wait(local.min(policy.max_retry_after))
}

#[cfg(test)]
mod tests {
    use super::{ProviderSourceKind as S, RetryDelayDecision as D, *};

    struct FixedJitter(f64);
    impl JitterSource for FixedJitter {
        fn next_ratio(&self) -> f64 {
            self.0
        }
    }
    fn mk(t: u32, g: u32, b: u32) -> Result<LogicalRequestPolicy, PolicyConfigError> {
        LogicalRequestPolicy::new(
            t,
            g,
            b,
            DEFAULT_MAX_RETRY_AFTER,
            DEFAULT_BASE_BACKOFF,
            DEFAULT_MAX_BACKOFF,
        )
    }

    #[test]
    fn p4_retry_after_is_minimum_delay_and_declines_over_cap() {
        let p = LogicalRequestPolicy::default();
        let (s, j) = (Duration::from_secs, FixedJitter(1.0));
        let d = |attempt, srv, rem| compute_retry_delay(&p, attempt, Some(s(srv)), s(rem), &j);
        assert_eq!(d(1, 25, 60), D::Wait(s(25)));
        assert_eq!(d(1, 60, 120), D::DeclineRetry);
        assert_eq!(d(1, 20, 20), D::DeclineRetry);
        assert_eq!(d(5, 2, 5), D::Wait(s(2)));
    }

    #[test]
    fn retry_after_parses_imf_fixdate_past_date_and_rejects_overflow_or_garbage() {
        let s = Duration::from_secs;
        let b = UNIX_EPOCH + s(784_111_767);
        let a = UNIX_EPOCH + s(784_111_800);
        let lp = UNIX_EPOCH + s(1_709_164_790);
        let f = |vals: &[&str], now| parse_retry_after(vals, now);
        assert_eq!(f(&["Sun, 06 Nov 1994 08:49:37 GMT"], b), Some(s(10)));
        assert_eq!(
            f(&["Sun, 06 Nov 1994 08:49:37 GMT"], a),
            Some(Duration::ZERO)
        );
        assert_eq!(f(&["Thu, 29 Feb 2024 00:00:00 GMT"], lp), Some(s(10)));
        assert_eq!(f(&["42"], b), Some(s(42)));
        assert_eq!(f(&["10", "10"], b), Some(s(10)));
        for bad in [
            &[][..],
            &[""],
            &["   "],
            &["-5"],
            &["+5"],
            &["18446744073709551615"],
            &["１０"],
            &["10", "20"],
            &["Sat, 29 Feb 2025 00:00:00 GMT"],
            &["Mon, 06 Nov 1994 08:49:37 GMT"],
            &["Sun, 06 Nov 1994 08:49:60 GMT"],
            &["Sunday, 06-Nov-94 08:49:37 GMT"],
            &["Sun Nov  6 08:49:37 1994"],
        ] {
            assert_eq!(f(bad, b), None, "expected None for {bad:?}");
        }
    }

    #[test]
    fn local_backoff_declines_when_delay_ge_remaining_deadline_and_clamps_to_cap() {
        let (s, ms) = (Duration::from_secs, Duration::from_millis);
        let p = LogicalRequestPolicy::new(4, 0, 2, s(5), ms(500), s(8)).unwrap_or_default();
        let d = |att, rem, r| compute_retry_delay(&p, att, None, s(rem), &FixedJitter(r));
        assert_eq!(d(1, 10, 0.0), D::Wait(ms(250)));
        assert_eq!(d(5, 10, 1.0), D::Wait(s(5)));
        assert_eq!(d(4, 4, 1.0), D::DeclineRetry);
        assert_eq!(d(u32::MAX, 10, 1.0), D::Wait(s(5)));
    }

    #[test]
    fn logical_request_policy_rejects_max_total_attempts_above_six() {
        type E = PolicyConfigError;
        assert_eq!(mk(7, 0, 2), Err(E::InvalidMaxTotalAttempts(7)));
        assert_eq!(mk(0, 0, 0), Err(E::InvalidMaxTotalAttempts(0)));
        assert_eq!(mk(4, 0, 3), Err(E::ByokRetriesExceedLimit(3)));
        let too_high = E::TransportRetriesExceedTotalAttempts("byok_transport_retries", 2, 1);
        assert_eq!(mk(1, 0, 2), Err(too_high));
        let p = LogicalRequestPolicy::default();
        assert_eq!(p.transport_retry_limit(S::SelfHostedGateway), 0);
        assert_eq!(p.transport_retry_limit(S::Byok), 2);
        assert_eq!(p.transport_retry_limit(S::ManagedBackend), 0);
        let mut b = LogicalRequestBudget::new(&p);
        assert_eq!(b.remaining_attempts(), 4);
        assert_eq!(
            (0..4).map(|_| b.try_consume_attempt()).collect::<Vec<_>>(),
            vec![Ok(1), Ok(2), Ok(3), Ok(4)]
        );
        assert!(!b.can_attempt());
        let err = BudgetExhausted {
            attempts_used: 4,
            max_total_attempts: 4,
        };
        assert_eq!(b.try_consume_attempt(), Err(err));
    }
}
