//! A statement as a table: its metrics against the periods they have figures for, each with the
//! change from a year before.

use super::{CompanyFacts, MetricId, Observation, PeriodKind, StatementRow};
use std::collections::BTreeMap;

/// One period.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TableColumn {
    /// The calendar year the fiscal year ends in.
    pub fiscal_year: i32,
    /// The quarter or half, for periods shorter than a year.
    pub fiscal_part: Option<u8>,
}

/// A figure of one metric in one period.
#[derive(Clone, Debug)]
pub struct TableCell {
    /// The figure and where it came from.
    pub observation: Observation,
    /// The change from the same period a year before, as a fraction of that figure's size.
    pub growth: Option<f64>,
}

/// One metric across the periods.
#[derive(Clone, Debug)]
pub struct TableRow {
    /// The figure.
    pub metric: MetricId,
    /// A part of the row above that is not one itself.
    pub part: bool,
    /// One per column; `None` where nothing was reported.
    pub cells: Vec<Option<TableCell>>,
}

/// A statement's figures by period.
#[derive(Clone, Debug, Default)]
pub struct StatementTable {
    /// Oldest first.
    pub columns: Vec<TableColumn>,
    /// The rows with a figure in some column.
    pub rows: Vec<TableRow>,
}

impl StatementTable {
    /// Nothing was reported for these periods.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

/// One row's figures by period.
type Figures = BTreeMap<(i32, u8), Observation>;

/// A period's place in time, whatever the day it ends on.
fn key(observation: &Observation) -> (i32, u8) {
    (
        observation.fiscal_year,
        observation.fiscal_part.unwrap_or(0),
    )
}

/// The change from `before` to `now`; none from nothing or zero.
fn growth(now: f64, before: Option<f64>) -> Option<f64> {
    before
        .filter(|before| *before != 0.0)
        .map(|before| (now - before) / before.abs())
}

impl CompanyFacts {
    /// The table of `rows` for periods of `kind`, of at most the newest `max_columns`.
    pub fn table(
        &self,
        rows: &[StatementRow],
        kind: PeriodKind,
        max_columns: usize,
    ) -> StatementTable {
        let series: Vec<(StatementRow, Figures)> = rows
            .iter()
            .map(|&row| {
                let values = self
                    .series(row.metric, kind)
                    .into_iter()
                    .map(|observation| (key(&observation), observation))
                    .collect();
                (row, values)
            })
            .collect();
        let mut periods: Vec<(i32, u8)> = series
            .iter()
            .flat_map(|(_, values)| values.keys().copied())
            .collect();
        periods.sort_unstable();
        periods.dedup();
        let periods = periods.split_off(periods.len().saturating_sub(max_columns));
        let rows = series
            .iter()
            .filter_map(|(row, values)| {
                let cells: Vec<Option<TableCell>> = periods
                    .iter()
                    .map(|&(year, part)| {
                        let observation = values.get(&(year, part))?;
                        let before = values.get(&(year - 1, part)).map(Observation::value);
                        Some(TableCell {
                            growth: growth(observation.value(), before),
                            observation: observation.clone(),
                        })
                    })
                    .collect();
                cells.iter().any(Option::is_some).then_some(TableRow {
                    metric: row.metric,
                    part: row.part,
                    cells,
                })
            })
            .collect();
        StatementTable {
            columns: periods
                .into_iter()
                .map(|(fiscal_year, part)| TableColumn {
                    fiscal_year,
                    fiscal_part: (part > 0).then_some(part),
                })
                .collect(),
            rows,
        }
    }
}
