use std::fmt;
use std::time::Duration;

/// Who was asked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Provider {
    /// Alpaca's market data API.
    Alpaca,
    /// The SEC's EDGAR system.
    Sec,
}

impl fmt::Display for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Alpaca => "Alpaca",
            Self::Sec => "SEC EDGAR",
        })
    }
}

/// Why no SEC filings are shown for a security. Showing another company's would be worse than
/// showing none.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NoCompany {
    /// EDGAR lists no company under the ticker: a fund share class, a foreign or delisted
    /// security.
    NotListed,
    /// EDGAR lists the ticker under a company of another name.
    NameMismatch,
    /// The company's own record does not claim the ticker.
    TickerNotClaimed,
}

/// Why data could not be had. The variant is what to decide on; the text is English for logs, and
/// an application words each variant itself.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Error {
    /// No keys are configured for the provider, so nothing was sent.
    #[error("no {0} keys")]
    MissingCredentials(Provider),
    /// The user gave no contact address, which the SEC requires, so nothing was sent to it.
    #[error("no contact address for the SEC")]
    MissingContact,
    /// No SEC company is known to be this security's.
    #[error("no SEC company for this security: {0:?}")]
    NoCompany(NoCompany),
    /// The provider did not accept the keys (HTTP 401).
    #[error("{0} did not accept the keys")]
    Unauthorized(Provider),
    /// The keys are good but not for this data (HTTP 403), for example a plan without it.
    #[error("the {0} plan does not include this data")]
    Forbidden(Provider),
    /// The provider asked to be left alone for a while (HTTP 429).
    #[error("{provider} is limiting requests")]
    RateLimited {
        /// Who asked.
        provider: Provider,
        /// How long it asked for, if it said.
        retry_after: Option<Duration>,
    },
    /// Any other status that is not a success.
    #[error("{provider} answered HTTP {status}")]
    Status {
        /// Who answered.
        provider: Provider,
        /// The HTTP status.
        status: u16,
    },
    /// No answer came.
    #[error("{provider} could not be reached: {detail}")]
    Network {
        /// Who was asked.
        provider: Provider,
        /// What failed.
        detail: String,
    },
    /// An answer came that is not what the provider documents. Cached data is kept.
    #[error("{provider} sent an unreadable answer: {detail}")]
    Malformed {
        /// Who answered.
        provider: Provider,
        /// What did not parse.
        detail: String,
    },
    /// The local cache could not be read or written.
    #[error("cache: {0}")]
    Cache(String),
}

impl Error {
    /// Asking again later may succeed without the user changing anything.
    pub fn is_transient(&self) -> bool {
        match self {
            Self::RateLimited { .. } | Self::Network { .. } | Self::Malformed { .. } => true,
            Self::Status { status, .. } => matches!(status, 408 | 425 | 500..=599),
            Self::MissingCredentials(_)
            | Self::MissingContact
            | Self::NoCompany(_)
            | Self::Unauthorized(_)
            | Self::Forbidden(_)
            | Self::Cache(_) => false,
        }
    }
}
