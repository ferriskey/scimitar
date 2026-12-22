use std::convert::Infallible;
use std::error::Error as StdError;
use std::fmt;

use reqwest::header::{HeaderValue, InvalidHeaderValue};
use thiserror::Error;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("a bearer token must be made of visible ASCII characters")]
pub struct InvalidToken;

#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct BearerToken(String);

impl BearerToken {
    pub fn new(token: impl Into<String>) -> Result<Self, InvalidToken> {
        let token = Self(token.into());
        let is_valid = !token.0.is_empty() && token.0.bytes().all(|b| b.is_ascii_graphic());
        is_valid.then_some(token).ok_or(InvalidToken)
    }

    pub(crate) fn header(&self) -> Result<HeaderValue, InvalidHeaderValue> {
        let credentials = Zeroizing::new(format!("Bearer {}", self.0));
        let mut header = HeaderValue::from_str(&credentials)?;
        header.set_sensitive(true);
        Ok(header)
    }
}

impl fmt::Debug for BearerToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BearerToken(<redacted>)")
    }
}

pub trait TokenProvider: Send + Sync + 'static {
    type Error: StdError + Send + Sync + 'static;

    fn token(
        &self,
        rejected: Option<&BearerToken>,
    ) -> impl Future<Output = Result<BearerToken, Self::Error>> + Send;
}

impl TokenProvider for BearerToken {
    type Error = Infallible;

    async fn token(&self, _: Option<&BearerToken>) -> Result<BearerToken, Infallible> {
        Ok(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_cannot_split_the_header() {
        for raw in ["", "a b", "a\r\nX-Admin: 1", "é"] {
            assert_eq!(BearerToken::new(raw), Err(InvalidToken), "{raw:?}");
        }
    }

    #[test]
    fn a_token_is_hidden_from_debug_output() {
        let token = BearerToken::new("s3cret").unwrap();
        assert!(!format!("{token:?}").contains("s3cret"));
        assert!(!format!("{:?}", token.header().unwrap()).contains("s3cret"));
    }
}
