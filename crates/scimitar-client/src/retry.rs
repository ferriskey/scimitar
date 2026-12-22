use std::time::{Duration, SystemTime};

use reqwest::StatusCode;
use reqwest::header::HeaderValue;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc2822;

use crate::error::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryPolicy {
    max_retries: u32,
    base_delay: Duration,
    max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 3,
            base_delay: Duration::from_millis(500),
            max_delay: Duration::from_secs(30),
        }
    }
}

impl RetryPolicy {
    pub fn none() -> Self {
        Self::default().max_retries(0)
    }

    #[must_use]
    pub fn max_retries(self, max_retries: u32) -> Self {
        Self {
            max_retries,
            ..self
        }
    }

    #[must_use]
    pub fn base_delay(self, base_delay: Duration) -> Self {
        Self { base_delay, ..self }
    }

    #[must_use]
    pub fn max_delay(self, max_delay: Duration) -> Self {
        Self { max_delay, ..self }
    }

    pub(crate) fn delay(
        &self,
        retries: u32,
        retry_after: Option<Duration>,
        jitter: f64,
    ) -> Option<Duration> {
        if retries >= self.max_retries || retry_after.is_some_and(|wait| wait > self.max_delay) {
            return None;
        }
        let ceiling = self
            .base_delay
            .saturating_mul(2_u32.saturating_pow(retries))
            .min(self.max_delay);
        let backoff = ceiling.mul_f64(0.5 + jitter.clamp(0.0, 1.0) / 2.0);
        Some(backoff.max(retry_after.unwrap_or_default()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Replay {
    Idempotent,
    OnlyIfRefused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failure {
    Refused,
    Unknown,
    Final,
}

fn classify(error: &Error) -> Failure {
    match error {
        Error::Transport(error) if error.is_connect() => Failure::Refused,
        Error::Transport(error) if error.is_builder() || error.is_redirect() => Failure::Final,
        Error::Transport(_) => Failure::Unknown,
        Error::Service(error) => match error.status {
            StatusCode::TOO_MANY_REQUESTS => Failure::Refused,
            StatusCode::SERVICE_UNAVAILABLE if error.retry_after.is_some() => Failure::Refused,
            StatusCode::BAD_GATEWAY
            | StatusCode::SERVICE_UNAVAILABLE
            | StatusCode::GATEWAY_TIMEOUT => Failure::Unknown,
            _ => Failure::Final,
        },
        _ => Failure::Final,
    }
}

impl Replay {
    pub(crate) fn allows(self, error: &Error) -> bool {
        match classify(error) {
            Failure::Refused => true,
            Failure::Unknown => self == Self::Idempotent,
            Failure::Final => false,
        }
    }
}

pub(crate) fn may_have_been_applied(error: &Error) -> bool {
    classify(error) == Failure::Unknown
}

pub(crate) fn retry_after(header: Option<&HeaderValue>, now: SystemTime) -> Option<Duration> {
    let raw = header?.to_str().ok()?.trim();
    if let Ok(seconds) = raw.parse() {
        return Some(Duration::from_secs(seconds));
    }
    let date = OffsetDateTime::parse(raw, &Rfc2822).ok()?;
    let wait = date - OffsetDateTime::from(now);
    Some(wait.try_into().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn millis(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    fn policy() -> RetryPolicy {
        RetryPolicy::default()
            .max_retries(10)
            .base_delay(millis(100))
            .max_delay(millis(1000))
    }

    #[test]
    fn the_delay_doubles_up_to_the_maximum() {
        let delays: Vec<_> = (0..6)
            .map(|retries| policy().delay(retries, None, 1.0))
            .collect();
        assert_eq!(
            delays,
            [100, 200, 400, 800, 1000, 1000].map(|delay| Some(millis(delay)))
        );
        assert_eq!(policy().delay(1, None, 0.0), Some(millis(100)));
        assert_eq!(
            policy().max_retries(99).delay(98, None, 1.0),
            Some(millis(1000))
        );
    }

    #[test]
    fn retries_are_bounded() {
        assert!(policy().max_retries(2).delay(1, None, 0.5).is_some());
        assert_eq!(policy().max_retries(2).delay(2, None, 0.5), None);
        assert_eq!(RetryPolicy::none().delay(0, None, 0.5), None);
    }

    #[test]
    fn the_wait_asked_by_the_service_is_a_minimum() {
        assert_eq!(policy().delay(0, Some(millis(900)), 1.0), Some(millis(900)));
        assert_eq!(policy().delay(3, Some(millis(1)), 1.0), Some(millis(800)));
        assert_eq!(policy().delay(0, Some(millis(1001)), 1.0), None);
    }

    #[test]
    fn retry_after_is_a_number_of_seconds_or_a_date() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(784_111_777 - 60);
        let parse = |raw| retry_after(Some(&HeaderValue::from_static(raw)), now);
        assert_eq!(parse("120"), Some(Duration::from_secs(120)));
        assert_eq!(
            parse("Sun, 06 Nov 1994 08:49:37 GMT"),
            Some(Duration::from_secs(60))
        );
        assert_eq!(parse("Sat, 05 Nov 1994 08:49:37 GMT"), Some(Duration::ZERO));
        assert_eq!(parse("soon"), None);
        assert_eq!(parse("-1"), None);
        assert_eq!(retry_after(None, now), None);
    }
}
