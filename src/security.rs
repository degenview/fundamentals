use std::fmt;

/// The most characters a US ticker takes, class suffix included.
const MAX_LEN: usize = 16;

/// A US-listed security as Alpaca writes it: `AAPL`, `BRK.B`.
///
/// Only letters, digits, `.` and `-` are accepted, so a symbol can be written into a request as
/// it is.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Symbol(String);

impl Symbol {
    /// The symbol, upper-cased, or `None` when `text` is not a ticker.
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        let valid = !text.is_empty()
            && text.len() <= MAX_LEN
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'));
        valid.then(|| Self(text.to_ascii_uppercase()))
    }

    /// The ticker.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Symbol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ticker_is_upper_cased_and_anything_else_is_refused() {
        assert_eq!(Symbol::new(" brk.b ").unwrap().as_str(), "BRK.B");
        for text in [
            "",
            "AAPL&x=1",
            "AA PL",
            "ABCDEFGHIJKLMNOPQ",
            "A,B",
            "BTC/USD",
            "Ä",
        ] {
            assert!(Symbol::new(text).is_none(), "{text}");
        }
    }
}
