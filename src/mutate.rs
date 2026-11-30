//! Deterministic damage to a provider's answer, for the tests that no answer can make the crate
//! panic: values replaced by extremes, keys and entries lost, lists made uneven.

use serde_json::{Value, json};

/// A small seeded generator, so a failing round can be run again.
pub(crate) struct Damage(u64);

impl Damage {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self, below: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % below
    }

    fn extreme(&mut self) -> Value {
        const TEXTS: [&str; 14] = [
            "",
            "0001-01-01",
            "9999-12-31",
            "2024-02-30",
            "1969-12-31",
            "-1",
            "10-K",
            "10-Q/A",
            "DEF 14A",
            "ü€𐍈",
            "9999-12-31T23:59:60.000Z",
            "../x",
            "2.02,,9.01",
            "99999999999999999999",
        ];
        match self.next(10) {
            0 => json!(0),
            1 => json!(-1.0e308),
            2 => json!(1.0e308),
            3 => json!(i64::MIN),
            4 => json!(u64::MAX),
            5 => Value::Null,
            6 => json!([]),
            7 => json!({}),
            8 => json!(true),
            _ => json!(TEXTS[self.next(TEXTS.len() as u64) as usize]),
        }
    }

    /// `value` with about one part in `rarity` damaged.
    pub(crate) fn apply(&mut self, value: &Value, rarity: u64) -> Value {
        if self.next(rarity * 4) == 0 {
            return self.extreme();
        }
        match value {
            Value::Object(map) => {
                let mut out = serde_json::Map::new();
                for (key, value) in map {
                    if self.next(rarity * 6) != 0 {
                        out.insert(key.clone(), self.apply(value, rarity));
                    }
                }
                Value::Object(out)
            }
            Value::Array(list) => {
                let mut out = Vec::new();
                for value in list {
                    match self.next(rarity * 3) {
                        0 => {}
                        1 => out.extend([self.apply(value, rarity), value.clone()]),
                        _ => out.push(self.apply(value, rarity)),
                    }
                }
                Value::Array(out)
            }
            Value::String(_) | Value::Number(_) if self.next(rarity) == 0 => self.extreme(),
            other => other.clone(),
        }
    }
}
