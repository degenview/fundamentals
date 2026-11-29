//! A metric's values period by period.
//!
//! **Periods.** A fact's period is its own start and end, classed by its length, so fiscal years
//! of any end month and of 52 or 53 weeks work. A fiscal year is named for the calendar year it
//! ends in.
//!
//! **Derivation.** Where a filer reports year-to-date figures (cash flows always, and no fourth
//! quarter at all), a quarter is the difference of two year-to-date figures of the same year, and
//! the second half the year less the first. Balances are never differenced; weighted share counts
//! are never derived; per-share figures derived so are marked approximate.
//!
//! **Revisions.** The same period may be stated again later with another value. Both the first
//! statement and the latest are kept, with when each became public.

use super::facts::{CompanyFacts, Fact};
use super::metric::{Formula, MetricId, MetricKind, MetricUnit, Term};
use crate::Day;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// Which periods are wanted.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PeriodKind {
    /// Fiscal quarters.
    Quarter,
    /// Fiscal half years.
    HalfYear,
    /// Fiscal years.
    Year,
    /// The twelve months ending with each quarter.
    TrailingTwelveMonths,
}

/// A figure as one filing stated it, or as derived from statements.
#[derive(Clone, Debug, PartialEq)]
pub struct Reported {
    /// The value.
    pub value: f64,
    /// When it became public: milliseconds since the Unix epoch. A derived figure is public once
    /// the last statement it needs is.
    pub public_ms: i64,
    /// The filing that stated it, or the last one a derived figure needed.
    pub accession: String,
    /// That filing's form.
    pub form: String,
    /// The day it was filed.
    pub filed: Day,
}

/// A metric's value for one period.
#[derive(Clone, Debug, PartialEq)]
pub struct Observation {
    /// The first day of the period; a balance's is its end.
    pub start: Day,
    /// The last day of the period.
    pub end: Day,
    /// The calendar year the fiscal year ends in.
    pub fiscal_year: i32,
    /// 1 to 4 for a quarter (and the quarter ending a trailing year), 1 or 2 for a half.
    pub fiscal_part: Option<u8>,
    /// As first reported.
    pub first: Reported,
    /// As most recently stated; the same as `first` unless restated.
    pub latest: Reported,
    /// Worked out from other figures rather than stated.
    pub derived: bool,
    /// A per-share figure derived by subtraction: close, not exact.
    pub approximate: bool,
    /// The XBRL concept it was read from, `us-gaap:Revenues`; `None` for a formula.
    pub concept: Option<String>,
}

impl Observation {
    /// The latest value.
    pub fn value(&self) -> f64 {
        self.latest.value
    }
}

/// The share by which two statements of a figure may differ and still be one figure.
const ROUNDING: f64 = 0.005;
/// A restatement beyond this share is taken to be of a differently made up business.
const OTHER_BUSINESS: f64 = 0.05;
/// Days a period of each length spans: quarters may be 12 to 16 weeks, years 52 or 53 weeks.
const QUARTER: std::ops::RangeInclusive<i32> = 75..=120;
const HALF: std::ops::RangeInclusive<i32> = 160..=205;
const NINE_MONTHS: std::ops::RangeInclusive<i32> = 250..=300;
const YEAR: std::ops::RangeInclusive<i32> = 340..=385;
/// The statements of a share count on a filing's cover are dated up to this long after the
/// period it reports.
const COVER_DAYS: i32 = 120;
/// How far behind the newest reported period a figure may end and still describe the company
/// now: an annual figure stays current until the next annual report, with some slack.
const CURRENT_DAYS: i32 = 460;

fn length(start: Day, end: Day) -> i32 {
    end.epoch_days() - start.epoch_days() + 1
}

/// One period's statements: the first and the latest.
#[derive(Clone)]
struct Value {
    first: Reported,
    latest: Reported,
    derived: bool,
    approximate: bool,
    concept: Option<String>,
}

fn reported(fact: &Fact) -> Reported {
    Reported {
        value: fact.value,
        public_ms: fact.public_ms,
        accession: fact.accession.clone(),
        form: fact.form.clone(),
        filed: fact.filed,
    }
}

/// Every stated period of a concept, `(start, end)` for a flow and `(end, end)` for a balance.
type Periods = BTreeMap<(Day, Day), Value>;

fn stated(facts: &[Fact], concept: &str, balance: bool) -> Periods {
    let mut periods = Periods::new();
    let mut ordered: Vec<&Fact> = facts
        .iter()
        .filter(|fact| fact.start.is_none() == balance)
        .collect();
    ordered.sort_by_key(|fact| fact.public_ms);
    for fact in ordered {
        let start = fact.start.unwrap_or(fact.end);
        periods
            .entry((start, fact.end))
            .and_modify(|value| {
                // Saying the same again is not a revision.
                if value.latest.value != fact.value {
                    value.latest = reported(fact);
                }
            })
            .or_insert_with(|| Value {
                first: reported(fact),
                latest: reported(fact),
                derived: false,
                approximate: false,
                concept: Some(concept.to_owned()),
            });
    }
    periods
}

/// `a` combined with `b`: public once both are.
fn combine(a: &Reported, b: &Reported, value: f64) -> Reported {
    let later = if a.public_ms >= b.public_ms { a } else { b };
    Reported {
        value,
        ..later.clone()
    }
}

/// `whole` less `part`. Where only one of them has since been restated, both are taken as first
/// stated; where that restatement is large (a business sold or spun off, which the neighbouring
/// periods are restated for) there is no such figure on either basis.
fn difference(whole: &Value, part: &Value, approximate: bool) -> Option<Value> {
    let moved = |value: &Value| {
        (value.latest.value - value.first.value).abs() / value.first.value.abs().max(1.0)
    };
    let (of_whole, of_part) = (moved(whole), moved(part));
    let first = combine(
        &whole.first,
        &part.first,
        whole.first.value - part.first.value,
    );
    let latest = if (of_whole > ROUNDING) == (of_part > ROUNDING) {
        combine(
            &whole.latest,
            &part.latest,
            whole.latest.value - part.latest.value,
        )
    } else if of_whole.max(of_part) <= OTHER_BUSINESS {
        first.clone()
    } else {
        return None;
    };
    Some(Value {
        first,
        latest,
        derived: true,
        approximate: approximate || whole.approximate || part.approximate,
        concept: whole.concept.clone(),
    })
}

/// Which concepts of one metric a filer uses for the same thing: those that agree on the newest
/// period both state. (Older ones may differ where one was since restated.)
#[derive(Default)]
struct Synonyms(HashSet<(String, String)>);

impl Synonyms {
    fn of(stated: &[Periods]) -> Self {
        let mut pairs = HashSet::new();
        for (at, a) in stated.iter().enumerate() {
            for b in &stated[at + 1..] {
                let newest = a
                    .iter()
                    .filter_map(|(key, one)| Some((key.1, one, b.get(key)?)))
                    .max_by_key(|(end, ..)| *end);
                let agree = newest.is_some_and(|(_, one, other)| {
                    (one.latest.value - other.latest.value).abs()
                        <= ROUNDING * one.latest.value.abs()
                });
                if !agree {
                    continue;
                }
                let concept = |periods: &Periods| periods.values().next()?.concept.clone();
                if let (Some(a), Some(b)) = (concept(a), concept(b)) {
                    pairs.insert((a.clone(), b.clone()));
                    pairs.insert((b, a));
                }
            }
        }
        Self(pairs)
    }

    /// Whether figures under `a` and `b` count the same thing.
    fn same(&self, a: &Option<String>, b: &Option<String>) -> bool {
        a == b
            || a.clone()
                .zip(b.clone())
                .is_some_and(|pair| self.0.contains(&pair))
    }
}

/// Adds the quarters and halves that year-to-date figures determine.
fn derive_parts(periods: &mut Periods, kind: MetricKind, synonyms: &Synonyms) {
    let approximate = kind == MetricKind::PerShare;
    // Year-to-date figures share the start of their fiscal year.
    let mut by_start: BTreeMap<Day, Vec<(Day, Value)>> = BTreeMap::new();
    for (&(start, end), value) in periods.iter() {
        by_start
            .entry(start)
            .or_default()
            .push((end, value.clone()));
    }
    for (first_start, cumulative) in &by_start {
        for (end, whole) in cumulative {
            for (part_end, part) in cumulative {
                if part_end >= end {
                    continue;
                }
                let start = part_end.plus(1);
                let rest = length(start, *end);
                // A quarter, or the second half of a year. Six months from any other point are
                // no fiscal period.
                let second_half = || {
                    HALF.contains(&rest)
                        && YEAR.contains(&length(*first_start, *end))
                        && HALF.contains(&length(*first_start, *part_end))
                };
                let wanted = QUARTER.contains(&rest) || second_half();
                // A stated figure is never replaced by a derived one. Figures counting different
                // things are not taken from one another.
                if wanted
                    && synonyms.same(&whole.concept, &part.concept)
                    && !periods.contains_key(&(start, *end))
                    && let Some(rest) = difference(whole, part, approximate)
                {
                    periods.insert((start, *end), rest);
                }
            }
        }
    }
}

/// Each metric's series of each kind of period, empty until first asked for.
#[derive(Clone, Debug, Default)]
pub(super) struct SeriesCache(OnceLock<Box<[OnceLock<Vec<Observation>>]>>);

/// How many kinds of [`PeriodKind`] there are.
const KINDS: usize = 4;

impl SeriesCache {
    fn slot(&self, metric: MetricId, kind: PeriodKind) -> &OnceLock<Vec<Observation>> {
        let slots = self.0.get_or_init(|| {
            (0..MetricId::ALL.len() * KINDS)
                .map(|_| OnceLock::new())
                .collect()
        });
        &slots[metric as usize * KINDS + kind as usize]
    }
}

/// Where a company's periods lie.
#[derive(Clone, Debug)]
pub(super) struct Calendar {
    /// The fiscal years, as `(start, end)`, oldest first.
    years: Vec<(Day, Day)>,
    /// The end of the newest period any figure is reported for. Balances alone do not say it:
    /// a cover page's share count is dated after the period.
    pub(super) newest: Option<Day>,
}

fn read_calendar(facts: &CompanyFacts) -> Calendar {
    Calendar {
        years: fiscal_years(facts),
        newest: facts
            .concepts
            .iter()
            .flat_map(|concept| &concept.facts)
            .filter(|fact| fact.start.is_some())
            .map(|fact| fact.end)
            .max(),
    }
}

/// The fiscal years the company's facts show, as `(start, end)`, oldest first. A registrant
/// with no annual report yet (new to the market, or newly reorganised) has none to go by: its
/// years are taken to start where its quarterly reports' year-to-date figures do.
fn fiscal_years(facts: &CompanyFacts) -> Vec<(Day, Day)> {
    let filed = |forms: &[&str], fact: &Fact| forms.iter().any(|form| fact.form.starts_with(form));
    let flows = || {
        facts
            .concepts
            .iter()
            .flat_map(|concept| &concept.facts)
            .filter_map(|fact| Some((fact.start?, fact)))
    };
    // A 10-Q may state a trailing year; only annual reports say where fiscal years end.
    let mut years: BTreeMap<Day, Day> = flows()
        .filter(|(start, fact)| {
            filed(&["10-K", "20-F", "40-F"], fact) && YEAR.contains(&length(*start, fact.end))
        })
        .map(|(start, fact)| (fact.end, start))
        .collect();
    if years.is_empty() {
        // Each filing's longest year-to-date figure of a period starts a fiscal year.
        let mut longest: HashMap<(&str, i32), Day> = HashMap::new();
        for (start, fact) in flows() {
            if filed(&["10-Q"], fact) && length(start, fact.end) <= *NINE_MONTHS.end() {
                let year_of_end = fact.end.ymd().0;
                let found = longest
                    .entry((fact.accession.as_str(), year_of_end))
                    .or_insert(start);
                *found = (*found).min(start);
            }
        }
        years = longest
            .into_values()
            .map(|start| (start.plus(364), start))
            .collect();
    }
    years.into_iter().map(|(end, start)| (start, end)).collect()
}

/// The fiscal year holding `end`, and when it began: a known year, or the one after the last.
fn fiscal_year(years: &[(Day, Day)], end: Day) -> Option<(i32, Day)> {
    if let Some(&(start, year_end)) = years.iter().find(|(s, e)| *s <= end && end <= *e) {
        return Some((year_end.ymd().0, start));
    }
    let &(_, last) = years.last()?;
    let start = last.plus(1);
    // Not yet closed by an annual report.
    (end > last && length(start, end) <= *YEAR.end()).then(|| (last.plus(364).ymd().0, start))
}

/// Which quarter or half of its fiscal year a period ending at `end` is.
fn part_of(year_start: Day, end: Day, parts: u8) -> u8 {
    let span = f64::from(365) / f64::from(parts);
    let part = (f64::from(length(year_start, end)) / span).round() as i64;
    part.clamp(1, i64::from(parts)) as u8
}

impl CompanyFacts {
    /// The values of `metric` for each period of `kind` that was reported or can be derived,
    /// oldest first.
    pub fn series(&self, metric: MetricId, kind: PeriodKind) -> Vec<Observation> {
        self.known(metric, kind).to_vec()
    }

    /// [`Self::series`] without a copy, worked out the first time it is asked for.
    fn known(&self, metric: MetricId, kind: PeriodKind) -> &[Observation] {
        self.cache
            .slot(metric, kind)
            .get_or_init(|| self.work_out(metric, kind))
    }

    fn work_out(&self, metric: MetricId, kind: PeriodKind) -> Vec<Observation> {
        let definition = metric.definition();
        if let Some(Formula::Quotient {
            numerator,
            less,
            denominator,
            scale,
            averaged,
        }) = definition.formula
        {
            let quotient = Quotient {
                numerator,
                less,
                denominator,
                scale,
                averaged,
            };
            return self.quotient(&quotient, kind);
        }
        let balance = definition.kind == MetricKind::Balance;
        let years = &self.calendar().years;
        let periods = self.periods(metric);
        let observation = |&(start, end): &(Day, Day), value: &Value, parts: u8| {
            let (fiscal_year, year_start) = fiscal_year(years, end)?;
            Some(Observation {
                start,
                end,
                fiscal_year,
                fiscal_part: (parts > 1).then(|| part_of(year_start, end, parts)),
                first: value.first.clone(),
                latest: value.latest.clone(),
                derived: value.derived,
                approximate: value.approximate,
                concept: value.concept.clone(),
            })
        };
        // A balance has no length: it belongs to the periods that end on its date.
        let ends = |lengths: &[std::ops::RangeInclusive<i32>]| -> BTreeSet<Day> {
            self.concepts
                .iter()
                .flat_map(|concept| &concept.facts)
                .filter(|fact| {
                    fact.start.is_some_and(|start| {
                        lengths.iter().any(|r| r.contains(&length(start, fact.end)))
                    })
                })
                .map(|fact| fact.end)
                .collect()
        };
        let pick = |wanted: std::ops::RangeInclusive<i32>, parts: u8| -> Vec<Observation> {
            periods
                .iter()
                .filter(|(key, _)| wanted.contains(&length(key.0, key.1)))
                .filter_map(|(key, value)| observation(key, value, parts))
                .collect()
        };
        let balances = |ends: BTreeSet<Day>, parts: u8| -> Vec<Observation> {
            ends.into_iter()
                .filter_map(|end| {
                    let value = periods.get(&(end, end))?;
                    observation(&(end, end), value, parts)
                })
                .collect()
        };
        let mut observations = match (kind, balance) {
            (PeriodKind::Quarter, false) => pick(QUARTER, 4),
            (PeriodKind::HalfYear, false) => pick(HALF, 2),
            (PeriodKind::Year, false) => pick(YEAR, 1),
            (PeriodKind::Quarter, true) => balances(ends(&[QUARTER, HALF, NINE_MONTHS, YEAR]), 4),
            (PeriodKind::HalfYear, true) => balances(ends(&[HALF, YEAR]), 2),
            (PeriodKind::Year, true) => balances(years.iter().map(|y| y.1).collect(), 1),
            // A balance's trailing year would be a sum of snapshots, which is meaningless.
            (PeriodKind::TrailingTwelveMonths, true) => Vec::new(),
            (PeriodKind::TrailingTwelveMonths, false) => {
                if definition.kind == MetricKind::WeightedShares {
                    Vec::new()
                } else {
                    trailing(&pick(QUARTER, 4))
                }
            }
        };
        observations.sort_by_key(|observation| observation.end);
        // Two statements of one period may differ by a day of its start; the later one counts.
        observations.dedup_by(|next, kept| {
            let same = next.end == kept.end;
            if same && next.latest.public_ms > kept.latest.public_ms {
                kept.latest = next.latest.clone();
            }
            same
        });
        observations
    }

    /// The figure that describes the company now: a balance's latest quarter; for anything that
    /// runs over time the latest twelve months, else the latest fiscal year (which is all some
    /// filers report). A single quarter's figure is never given as such a figure, except for a
    /// ratio that has no twelve months. A figure the filer stopped reporting is not one: none is
    /// given rather than one from years ago.
    pub fn latest(&self, metric: MetricId) -> Option<Observation> {
        let newest = self.calendar().newest?;
        self.most_recent(metric)
            .filter(|found| newest.epoch_days() - found.end.epoch_days() <= CURRENT_DAYS)
    }

    pub(super) fn calendar(&self) -> &Calendar {
        self.calendar.get_or_init(|| read_calendar(self))
    }

    /// [`Self::latest`], however old.
    fn most_recent(&self, metric: MetricId) -> Option<Observation> {
        let last = |kind| self.known(metric, kind).last().cloned();
        if metric.kind() == MetricKind::Balance {
            return last(PeriodKind::Quarter);
        }
        // Where a year ends with the trailing twelve months, the year as stated is exact and the
        // sum of its quarters may not be (a fourth quarter's per-share figure is worked out).
        let twelve_months = match (
            last(PeriodKind::TrailingTwelveMonths),
            last(PeriodKind::Year),
        ) {
            (Some(trailing), Some(year)) if year.end >= trailing.end => Some(year),
            (Some(trailing), _) => Some(trailing),
            (None, year) => year,
        };
        match metric.kind() {
            MetricKind::Ratio => twelve_months.or_else(|| last(PeriodKind::Quarter)),
            _ => twelve_months,
        }
    }

    /// A metric's figure for the period ending on each day: the quarter's where there is one,
    /// else the half's or the year's. What a results release reports.
    pub fn by_period_end(&self, metric: MetricId) -> HashMap<Day, Observation> {
        let mut by_end = HashMap::new();
        // Later kinds win: a fiscal year's last quarter ends on the year's day.
        for kind in [PeriodKind::Year, PeriodKind::HalfYear, PeriodKind::Quarter] {
            for observation in self.series(metric, kind) {
                by_end.insert(observation.end, observation);
            }
        }
        by_end
    }

    /// Every period of `metric`: from its concepts in order of preference, then derived, then
    /// from its formula.
    fn periods(&self, metric: MetricId) -> Periods {
        let definition = metric.definition();
        let balance = definition.kind == MetricKind::Balance;
        let unit = match (definition.unit, &self.currency) {
            (MetricUnit::Shares, _) => "shares".to_owned(),
            (MetricUnit::Money, Some(currency)) => currency.clone(),
            (MetricUnit::MoneyPerShare, Some(currency)) => format!("{currency}/shares"),
            // A ratio has no facts of its own (see `quotient`).
            (MetricUnit::Percent | MetricUnit::Times, _) | (_, None) => return Periods::new(),
        };
        let mut periods = Periods::new();
        let mut by_concept = Vec::new();
        for &(taxonomy, tag) in definition.concepts {
            let facts = self.facts_of(taxonomy, tag, &unit);
            let name = format!("{taxonomy}:{tag}");
            let found = if taxonomy == "dei" {
                self.cover(facts, &name)
            } else {
                stated(facts, &name, balance)
            };
            // Per period: an earlier concept wins, a later one fills what it left out. A zero
            // beside a figure under another concept is a placeholder, not the figure.
            by_concept.push(found.clone());
            for (key, value) in found {
                match periods.entry(key) {
                    Entry::Vacant(entry) => {
                        entry.insert(value);
                    }
                    Entry::Occupied(mut entry)
                        if definition.kind == MetricKind::Flow
                            && entry.get().latest.value == 0.0
                            && value.latest.value != 0.0 =>
                    {
                        entry.insert(value);
                    }
                    Entry::Occupied(_) => {}
                }
            }
        }
        if matches!(definition.kind, MetricKind::Flow | MetricKind::PerShare) {
            derive_parts(&mut periods, definition.kind, &Synonyms::of(&by_concept));
        }
        if let Some(formula) = definition.formula {
            self.apply(formula, &mut periods);
        }
        periods
    }

    /// A cover page's share count is dated when the report was prepared, not at the period's end:
    /// it is attributed to the period the filing reports.
    fn cover(&self, facts: &[Fact], concept: &str) -> Periods {
        let mut period_ends: BTreeSet<Day> = BTreeSet::new();
        for fact in self.concepts.iter().flat_map(|c| &c.facts) {
            if fact.start.is_some() {
                period_ends.insert(fact.end);
            }
        }
        let moved: Vec<Fact> = facts
            .iter()
            .filter_map(|fact| {
                let end = *period_ends.range(..=fact.end).next_back()?;
                (length(end, fact.end) <= COVER_DAYS).then(|| Fact {
                    end,
                    start: None,
                    ..fact.clone()
                })
            })
            .collect();
        stated(&moved, concept, true)
    }

    /// A ratio's values: from its inputs' own series of `kind`, matched by period end. A
    /// balance has no trailing twelve months, so the quarter's balance serves them.
    fn quotient(&self, quotient: &Quotient, kind: PeriodKind) -> Vec<Observation> {
        let twelve_months = matches!(kind, PeriodKind::Year | PeriodKind::TrailingTwelveMonths);
        if quotient.averaged && !twelve_months {
            return Vec::new();
        }
        let by_end = |metric: MetricId| -> HashMap<Day, Observation> {
            let kind = if metric.kind() == MetricKind::Balance
                && kind == PeriodKind::TrailingTwelveMonths
            {
                PeriodKind::Quarter
            } else {
                kind
            };
            self.series(metric, kind)
                .into_iter()
                .map(|observation| (observation.end, observation))
                .collect()
        };
        let numerators: Vec<_> = quotient.numerator.iter().map(|&m| by_end(m)).collect();
        let less: Vec<_> = quotient.less.iter().map(|&m| by_end(m)).collect();
        let denominators = by_end(quotient.denominator);
        // The balance a year before, within the slack of a 52 or 53 week year.
        let year_before = |end: Day| {
            denominators
                .values()
                .find(|o| YEAR.contains(&length(o.end.plus(1), end)))
        };
        let mut ends: Vec<Day> = numerators
            .first()
            .map(|first| first.keys().copied().collect())
            .unwrap_or_default();
        ends.sort_unstable();
        ends.into_iter()
            .filter_map(|end| {
                let top: Vec<&Observation> = numerators
                    .iter()
                    .map(|series| series.get(&end))
                    .collect::<Option<_>>()?;
                let taken: Vec<&Observation> = less
                    .iter()
                    .map(|series| series.get(&end))
                    .collect::<Option<_>>()?;
                let bottom = denominators.get(&end)?;
                let before = if quotient.averaged {
                    Some(year_before(end)?)
                } else {
                    None
                };
                let value = |pick: fn(&Observation) -> &Reported| -> Option<f64> {
                    let sum =
                        |list: &[&Observation]| list.iter().map(|o| pick(o).value).sum::<f64>();
                    let denominator = match before {
                        Some(before) => (pick(bottom).value + pick(before).value) / 2.0,
                        None => pick(bottom).value,
                    };
                    (denominator > 0.0)
                        .then(|| (sum(&top) - sum(&taken)) / denominator * quotient.scale)
                };
                let inputs: Vec<&Observation> = top
                    .iter()
                    .chain(&taken)
                    .copied()
                    .chain([bottom])
                    .chain(before)
                    .collect();
                let reported = |pick: fn(&Observation) -> &Reported, value: f64| {
                    let latest = inputs
                        .iter()
                        .map(|o| pick(o))
                        .max_by_key(|reported| reported.public_ms)?;
                    Some(Reported {
                        value,
                        ..latest.clone()
                    })
                };
                let first = value(|o| &o.first)?;
                let latest = value(|o| &o.latest)?;
                Some(Observation {
                    first: reported(|o| &o.first, first)?,
                    latest: reported(|o| &o.latest, latest)?,
                    derived: true,
                    approximate: inputs.iter().any(|o| o.approximate),
                    concept: None,
                    ..(*top.first()?).clone()
                })
            })
            .collect()
    }

    /// Fills the balances left out from other balances (see [`Formula::Balance`]).
    fn balance(&self, terms: &[Term], periods: &mut Periods) {
        let Some(currency) = &self.currency else {
            return;
        };
        let reported: Vec<Periods> = terms
            .iter()
            .map(|term| {
                let mut found = Periods::new();
                for &(taxonomy, tag) in term.concepts {
                    let facts = self.facts_of(taxonomy, tag, currency);
                    for (date, value) in stated(facts, &format!("{taxonomy}:{tag}"), true) {
                        found.entry(date).or_insert(value);
                    }
                }
                found
            })
            .collect();
        let dates: BTreeSet<(Day, Day)> = reported.iter().flat_map(|r| r.keys().copied()).collect();
        for date in dates {
            let complete = terms
                .iter()
                .zip(&reported)
                .all(|(term, found)| !term.required || found.contains_key(&date));
            if !complete || periods.contains_key(&date) {
                continue;
            }
            let mut total: Option<Value> = None;
            for (term, found) in terms.iter().zip(&reported) {
                let Some(value) = found.get(&date) else {
                    continue;
                };
                let signed = |reported: &Reported| term.sign * reported.value;
                total = Some(match total {
                    None => {
                        let mut value = value.clone();
                        value.first.value = signed(&value.first);
                        value.latest.value = signed(&value.latest);
                        value
                    }
                    Some(mut total) => {
                        let first = total.first.value + signed(&value.first);
                        let latest = total.latest.value + signed(&value.latest);
                        total.first = combine(&total.first, &value.first, first);
                        total.latest = combine(&total.latest, &value.latest, latest);
                        total
                    }
                });
            }
            let Some(mut total) = total else {
                continue;
            };
            total.derived = true;
            total.concept = None;
            periods.insert(date, total);
        }
    }

    /// Fills periods the concepts left out from figures of the same period.
    fn apply(&self, formula: Formula, periods: &mut Periods) {
        let (inputs, sum) = match formula {
            Formula::Balance(terms) => return self.balance(terms, periods),
            Formula::Sum(inputs) => (inputs, true),
            Formula::Difference(inputs) => (inputs, false),
            // Ratios are worked out from whole series, see `quotient`.
            Formula::Quotient { .. } => return,
        };
        let Some((first, rest)) = inputs.split_first() else {
            return;
        };
        let others: Vec<Periods> = rest.iter().map(|&metric| self.periods(metric)).collect();
        for (key, mut value) in self.periods(*first) {
            if periods.contains_key(&key) {
                continue;
            }
            let Some(found) = others
                .iter()
                .map(|other| other.get(&key))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            for other in found {
                let sign = if sum { 1.0 } else { -1.0 };
                value.first = combine(
                    &value.first,
                    &other.first,
                    value.first.value + sign * other.first.value,
                );
                value.latest = combine(
                    &value.latest,
                    &other.latest,
                    value.latest.value + sign * other.latest.value,
                );
                value.approximate |= other.approximate;
            }
            value.derived = true;
            value.concept = None;
            periods.insert(key, value);
        }
    }
}

/// The parts of [`Formula::Quotient`].
struct Quotient {
    numerator: &'static [MetricId],
    less: &'static [MetricId],
    denominator: MetricId,
    scale: f64,
    averaged: bool,
}

/// The sum of each run of four consecutive quarters.
fn trailing(quarters: &[Observation]) -> Vec<Observation> {
    let mut quarters = quarters.to_vec();
    quarters.sort_by_key(|quarter| quarter.end);
    quarters
        .windows(4)
        .filter(|run| {
            run.windows(2).all(|pair| {
                QUARTER.contains(&(pair[1].end.epoch_days() - pair[0].end.epoch_days()))
            })
        })
        .map(|run| {
            let total = |pick: fn(&Observation) -> &Reported| {
                run.iter().map(pick).fold(None::<Reported>, |total, next| {
                    Some(match total {
                        None => next.clone(),
                        Some(total) => combine(&total, next, total.value + next.value),
                    })
                })
            };
            let last = &run[3];
            Observation {
                start: run[0].start,
                first: total(|o| &o.first).unwrap_or_else(|| last.first.clone()),
                latest: total(|o| &o.latest).unwrap_or_else(|| last.latest.clone()),
                derived: true,
                approximate: run.iter().any(|o| o.approximate),
                ..last.clone()
            }
        })
        .collect()
}
