//! The name Alpaca gives a security, `GET /v2/assets/{symbol}`: what its company is confirmed by.
//!
//! The assets are part of the trading API, whose host depends on the account the credentials belong to:
//! paper first, then live.

use super::{body_of, send};
use crate::pace::Pacer;
use crate::transport::Transport;
use crate::{AlpacaAuth, Error, NoCompany, Provider, Symbol};
use serde::Deserialize;

const HOSTS: [&str; 2] = [
    "https://paper-api.alpaca.markets",
    "https://api.alpaca.markets",
];

pub(crate) fn asset_name(
    transport: &dyn Transport,
    pacer: &Pacer,
    auth: &AlpacaAuth,
    symbol: &Symbol,
) -> Result<String, Error> {
    #[derive(Deserialize)]
    struct Asset {
        name: String,
    }
    let mut refused = Error::Unauthorized(Provider::Alpaca);
    for host in HOSTS {
        let url = format!("{host}/v2/assets/{symbol}");
        match body_of(send(transport, pacer, auth, url)) {
            Ok(body) => {
                return serde_json::from_slice::<Asset>(&body)
                    .map(|asset| asset.name)
                    .map_err(|error| Error::Malformed {
                        provider: Provider::Alpaca,
                        detail: error.to_string(),
                    });
            }
            // These credentials belong to the other host's accounts.
            Err(error @ (Error::Unauthorized(_) | Error::Forbidden(_))) => refused = error,
            Err(Error::Status { status: 404, .. }) => {
                return Err(Error::NoCompany(NoCompany::NotListed));
            }
            Err(error) => return Err(error),
        }
    }
    Err(refused)
}
