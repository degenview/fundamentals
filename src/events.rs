//! Corporate actions of one security. These describe what happened to a share; they never change
//! a price.

use crate::Day;
use serde::{Deserialize, Serialize};

/// What part of a cash payment is.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub enum CashCharacter {
    /// An ordinary dividend, as far as the provider says.
    #[default]
    Dividend,
    /// A return of the holder's own capital.
    ReturnOfCapital,
    /// Interest.
    Interest,
}

/// What a dividend pays for each share held.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub enum Payment {
    /// Cash.
    Cash {
        /// Amount per share, as paid then: not restated for later splits.
        amount: f64,
        /// ISO 4217 code, or `None` when the provider did not say.
        currency: Option<String>,
        /// A one-off dividend, outside the regular schedule.
        special: bool,
        /// What the payment is.
        character: CashCharacter,
    },
    /// New shares.
    Stock {
        /// Shares received per share held.
        shares_per_share: f64,
    },
}

/// A dividend. The ex-date is the first day the shares trade without it.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Dividend {
    /// The provider's id of the action.
    pub id: String,
    /// First day without the dividend.
    pub ex_date: Day,
    /// Day a holder must be on record.
    pub record_date: Option<Day>,
    /// Day it is paid.
    pub payable_date: Option<Day>,
    /// What it pays.
    pub payment: Payment,
}

/// A forward or reverse split: every `old_shares` shares become `new_shares`.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Split {
    /// The provider's id of the action.
    pub id: String,
    /// First day the shares trade split.
    pub ex_date: Day,
    /// Day a holder must be on record.
    pub record_date: Option<Day>,
    /// Day the new shares are delivered.
    pub payable_date: Option<Day>,
    /// The `1` of a 4-for-1.
    pub old_shares: f64,
    /// The `4` of a 4-for-1.
    pub new_shares: f64,
}

impl Split {
    /// Shares become fewer.
    pub fn is_reverse(&self) -> bool {
        self.new_shares < self.old_shares
    }

    /// New shares per old share: 4 for a 4-for-1, 0.1 for a 1-for-10.
    pub fn factor(&self) -> f64 {
        self.new_shares / self.old_shares
    }
}

/// Every known action of one security, each list oldest first.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct CorporateActions {
    /// Cash and stock dividends, by ex-date.
    pub dividends: Vec<Dividend>,
    /// Forward and reverse splits, by ex-date.
    pub splits: Vec<Split>,
}

impl CorporateActions {
    /// Orders both lists by ex-date and drops an action listed twice.
    pub(crate) fn normalized(mut self) -> Self {
        self.dividends
            .sort_by(|a, b| (a.ex_date, &a.id).cmp(&(b.ex_date, &b.id)));
        self.dividends.dedup_by(|a, b| a.id == b.id);
        self.splits
            .sort_by(|a, b| (a.ex_date, &a.id).cmp(&(b.ex_date, &b.id)));
        self.splits.dedup_by(|a, b| a.id == b.id);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(old_shares: f64, new_shares: f64) -> Split {
        Split {
            id: "s".into(),
            ex_date: Day::from_epoch_days(0),
            record_date: None,
            payable_date: None,
            old_shares,
            new_shares,
        }
    }

    #[test]
    fn a_ratio_is_never_read_backwards() {
        let forward = split(1.0, 4.0);
        assert!(!forward.is_reverse());
        assert_eq!(forward.factor(), 4.0);
        let reverse = split(10.0, 1.0);
        assert!(reverse.is_reverse());
        assert_eq!(reverse.factor(), 0.1);
    }
}
