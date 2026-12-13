//! Alpaca's corporate actions, `GET /v1/corporate-actions` of the market data API.
//!
//! Verified against the endpoint's reference: the parameters, the `corporate_actions` groups and
//! their fields, and pagination by `next_page_token`. The endpoint filters its date range by the
//! day Alpaca processed an action, not by ex-date, and gives no declaration or announcement date.

mod asset;
mod wire;

use crate::pace::Pacer;
use crate::transport::{Request, Response, Transport, TransportError};
use crate::{CorporateActions, Day, Error, Provider, Symbol};
pub(crate) use asset::asset_name;
use std::fmt;
use std::time::Duration;

const URL: &str = "https://data.alpaca.markets/v1/corporate-actions";
const TYPES: &str = "cash_dividend,stock_dividend,forward_split,reverse_split";
/// Where histories begin, matching Alpaca's bars.
const FIRST_DAY: &str = "2000-01-01";
/// How far past today actions already announced are asked for.
const DAYS_AHEAD: i32 = 366;
const MAX_BODY_BYTES: u64 = 4 * 1024 * 1024;
/// Far more than any security has had: 1000 actions to a page. Reaching it means the pagination
/// is not ending, and the answer is refused rather than cut short.
const MAX_PAGES: usize = 20;

/// An Alpaca key id and secret.
#[derive(Clone)]
pub struct AlpacaKeys {
    /// `APCA-API-KEY-ID`.
    pub key_id: String,
    /// `APCA-API-SECRET-KEY`.
    pub secret: String,
}

impl fmt::Debug for AlpacaKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AlpacaKeys(..)")
    }
}

/// How a request proves whose it is: the user's API keys, or the access token of a sign-in with
/// Alpaca (OAuth), which the application obtains itself.
#[derive(Clone)]
pub enum AlpacaAuth {
    /// An API key id and secret, sent as `APCA-API-KEY-ID` and `APCA-API-SECRET-KEY`.
    Keys(AlpacaKeys),
    /// An OAuth access token, sent as `Authorization: Bearer`.
    Token(String),
}

impl fmt::Debug for AlpacaAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Keys(_) => "AlpacaAuth::Keys(..)",
            Self::Token(_) => "AlpacaAuth::Token(..)",
        })
    }
}

impl AlpacaAuth {
    /// The headers that carry it. They hold a secret: only into a request.
    fn headers(&self) -> Vec<(&'static str, String)> {
        match self {
            Self::Keys(keys) => vec![
                ("APCA-API-KEY-ID", keys.key_id.clone()),
                ("APCA-API-SECRET-KEY", keys.secret.clone()),
            ],
            Self::Token(token) => vec![("Authorization", format!("Bearer {token}"))],
        }
    }
}

/// Where the user's Alpaca credentials come from. Asked on a worker thread before each download.
pub trait AlpacaCredentials: Send + Sync {
    /// The keys, or `None` when none are configured.
    fn keys(&self) -> Option<AlpacaKeys>;

    /// What a request is sent with. By default the keys; an application that also offers a sign-in
    /// with Alpaca overrides it to return the token first, so the sign-in is used while there is
    /// one and the keys remain for when it is gone.
    fn auth(&self) -> Option<AlpacaAuth> {
        self.keys().map(AlpacaAuth::Keys)
    }
}

/// One signed GET.
fn send(
    transport: &dyn Transport,
    pacer: &Pacer,
    auth: &AlpacaAuth,
    url: String,
) -> Result<Response, TransportError> {
    pacer.wait();
    transport.get(&Request {
        url,
        headers: auth.headers(),
        max_body_bytes: MAX_BODY_BYTES,
    })
}

/// Every dividend and split of `symbol`, including those announced for the year after `today`.
pub(crate) fn corporate_actions(
    transport: &dyn Transport,
    pacer: &Pacer,
    auth: &AlpacaAuth,
    symbol: &Symbol,
    today: Day,
) -> Result<CorporateActions, Error> {
    let first_page = format!(
        "{URL}?symbols={symbol}&types={TYPES}&start={FIRST_DAY}&end={}&limit=1000&sort=asc",
        today.plus(DAYS_AHEAD)
    );
    let mut collected = wire::Collected::default();
    let mut url = first_page.clone();
    for _ in 0..MAX_PAGES {
        let body = body_of(send(transport, pacer, auth, url))?;
        match collected.add_page(&body).map_err(malformed)? {
            Some(token) => url = format!("{first_page}&page_token={}", query_escape(&token)),
            None => return collected.finish().map_err(malformed),
        }
    }
    Err(malformed(format!("more than {MAX_PAGES} pages")))
}

fn body_of(response: Result<Response, TransportError>) -> Result<Vec<u8>, Error> {
    let provider = Provider::Alpaca;
    let response = response.map_err(|error| match error {
        TransportError::Network(detail) => Error::Network { provider, detail },
        too_large @ TransportError::BodyTooLarge(_) => malformed(too_large.to_string()),
    })?;
    match response.status {
        200..=299 => Ok(response.body),
        401 => Err(Error::Unauthorized(provider)),
        403 => Err(Error::Forbidden(provider)),
        429 => Err(Error::RateLimited {
            provider,
            retry_after: response
                .retry_after
                .and_then(|text| text.trim().parse().ok())
                .map(Duration::from_secs),
        }),
        status => Err(Error::Status { provider, status }),
    }
}

fn malformed(detail: String) -> Error {
    Error::Malformed {
        provider: Provider::Alpaca,
        detail,
    }
}

/// Percent-encodes a value for a query string.
fn query_escape(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests;
