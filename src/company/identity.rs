//! Whether an Alpaca security and an SEC registrant are the same company. A ticker alone is not
//! proof: tickers are reused. Nothing is shown for a security that is not confirmed.

use crate::Symbol;

/// Words that say what kind of legal entity or share a name is, not whose.
const NOISE: &[&str] = &[
    "a",
    "ads",
    "adr",
    "ag",
    "american",
    "and",
    "b",
    "bhd",
    "c",
    "capital",
    "class",
    "co",
    "common",
    "company",
    "corp",
    "corporation",
    "de",
    "depositary",
    "each",
    "group",
    "holding",
    "holdings",
    "inc",
    "incorporated",
    "limited",
    "llc",
    "lp",
    "ltd",
    "new",
    "nv",
    "ordinary",
    "plc",
    "representing",
    "sa",
    "se",
    "share",
    "shares",
    "stock",
    "the",
];
/// The shortest run of letters two names must share when their words are split differently.
const MIN_JOINED: usize = 5;

/// How the SEC writes a ticker: share classes with a dash (`BRK-B`).
pub(crate) fn sec_ticker(symbol: &Symbol) -> String {
    symbol.as_str().replace('.', "-")
}

fn words(name: &str) -> Vec<String> {
    name.to_lowercase()
        .replace('\'', "")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty() && !NOISE.contains(word))
        .map(str::to_owned)
        .collect()
}

/// The two names are of one company: their first significant words match, or one reads as the
/// start of the other written without spaces (`JP Morgan` and `JPMORGAN`).
pub(crate) fn names_agree(security: &str, registrant: &str) -> bool {
    let (a, b) = (words(security), words(registrant));
    let leading = a.len().min(b.len()).min(2);
    if leading == 0 {
        return false;
    }
    if a[..leading] == b[..leading] {
        return true;
    }
    let (a, b) = (a.concat(), b.concat());
    a.len().min(b.len()) >= MIN_JOINED && (a.starts_with(&b) || b.starts_with(&a))
}
