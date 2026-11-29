//! A company's figures, normalized from its XBRL facts: what each metric is ([`MetricId`]), the
//! periods it was reported or can be derived for, and how each industry lays out its statements.
//!
//! Nothing is guessed. A period a company did not report, and that cannot be derived from what it
//! did report, has no value.

mod facts;
mod metric;
mod series;
mod statement;
mod table;
#[cfg(test)]
mod tests;

pub use facts::CompanyFacts;
pub(crate) use facts::parse as parse_facts;
pub use metric::{MetricId, MetricKind, MetricUnit};
pub use series::{Observation, PeriodKind, Reported};
pub use statement::{Industry, Statement, StatementRow};
pub use table::{StatementTable, TableCell, TableColumn, TableRow};
