//! Company fundamentals and corporate events, fetched from the providers themselves, normalized,
//! and cached on the user's machine.
//!
//! The entry point is [`Fundamentals`]. It is cheap to clone, never blocks its caller, and does
//! its network and disk work on threads of its own:
//!
//! 1. [`Fundamentals::request`] says a security is wanted, each time it is about to be shown.
//!    It queues a download only when what is there is stale.
//! 2. [`Fundamentals::snapshot`] returns what is known now, from memory: the cached data first,
//!    then the refreshed data.
//! 3. The [`Config::on_change`] callback says a snapshot changed.
//!
//! The crate owns no HTTP stack, credential store or user interface. The application supplies a
//! [`Transport`], the provider keys ([`AlpacaCredentials`]), the user's contact address for the
//! SEC ([`SecContact`]) and a [`Clock`].
//!
//! Nothing here is invented: a value a provider does not give is absent, never zero.

mod alpaca;
mod clock;
mod company;
mod day;
mod dividends;
mod error;
mod events;
mod financials;
mod lock;
#[cfg(test)]
mod mutate;
mod pace;
mod runtime;
mod sec;
mod security;
mod store;
mod transport;
mod valuation;

#[cfg(any(test, feature = "testing"))]
pub mod testing;

pub use alpaca::{AlpacaAuth, AlpacaCredentials, AlpacaKeys};
pub use clock::{Clock, SystemClock};
pub use company::{Cik, CompanyFilings, Filing, ResultsRelease};
pub use day::{Day, ParseDayError};
pub use dividends::{DividendSummary, Frequency};
pub use error::{Error, NoCompany, Provider};
pub use events::{CashCharacter, CorporateActions, Dividend, Payment, Split};
pub use financials::{
    CompanyFacts, Industry, MetricId, MetricKind, MetricUnit, Observation, PeriodKind, Reported,
    Statement, StatementRow, StatementTable, TableCell, TableColumn, TableRow,
};
pub use runtime::{Config, Dataset, Fundamentals, Part, Priority, Slot, Snapshot};
pub use sec::{SecContact, is_contact};
pub use security::Symbol;
#[cfg(feature = "ureq")]
pub use transport::UreqTransport;
pub use transport::{Request, Response, Transport, TransportError};
pub use valuation::{Unavailable, Valuation, ValuationId, ValuationInput, split_factor, valuation};
