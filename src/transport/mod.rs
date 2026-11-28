//! How the crate reaches the network: one GET. Pacing, retries and what a status means are the
//! crate's own, so a transport only has to send the request and hand back what came.

#[cfg(feature = "ureq")]
mod ureq;

#[cfg(feature = "ureq")]
pub use self::ureq::UreqTransport;

use std::fmt;

/// A GET to send.
#[derive(Clone)]
pub struct Request {
    /// The address.
    pub url: String,
    /// Header names and values. They may hold the user's keys: send them to the address's host
    /// only, also across redirects.
    pub headers: Vec<(&'static str, String)>,
    /// The most bytes the body may hold once decompressed.
    pub max_body_bytes: u64,
}

/// Names the headers and leaves their values out.
impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<_> = self.headers.iter().map(|(name, _)| name).collect();
        f.debug_struct("Request")
            .field("url", &self.url)
            .field("headers", &names)
            .field("max_body_bytes", &self.max_body_bytes)
            .finish()
    }
}

/// What came back, whatever its status.
#[derive(Clone, Debug, Default)]
pub struct Response {
    /// The HTTP status.
    pub status: u16,
    /// The decompressed body.
    pub body: Vec<u8>,
    /// The `Retry-After` header.
    pub retry_after: Option<String>,
}

/// No response came.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum TransportError {
    /// The connection failed, timed out or broke while the body was read.
    #[error("{0}")]
    Network(String),
    /// The body held more than the request allowed.
    #[error("response exceeds {0} bytes")]
    BodyTooLarge(u64),
}

/// Sends GETs. A status of 400 or above is a [`Response`], not an error. Implementations must
/// accept compressed responses and bound the time a request takes.
pub trait Transport: Send + Sync {
    /// Sends one request.
    fn get(&self, request: &Request) -> Result<Response, TransportError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_printed_for_debugging_leaves_header_values_out() {
        let request = Request {
            url: "https://example.test/".into(),
            headers: vec![("APCA-API-SECRET-KEY", "s3cr3t".into())],
            max_body_bytes: 1,
        };
        let printed = format!("{request:?} {request:#?}");
        assert!(printed.contains("APCA-API-SECRET-KEY"));
        assert!(!printed.contains("s3cr3t"));
    }
}
