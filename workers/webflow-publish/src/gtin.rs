// A GTIN is text, never a number: 14 digits, check digit verified.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Gtin14(String);

impl TryFrom<String> for Gtin14 {
    type Error = String;
    fn try_from(raw: String) -> Result<Self, Self::Error> {
        let s = raw.trim();
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err("gtin: digits only".into());
        }
        if ![8, 12, 13, 14].contains(&s.len()) {
            return Err("gtin: must be 8, 12, 13 or 14 digits".into());
        }
        let g = format!("{s:0>14}"); // pad on the left, as text
        let d: Vec<u32> = g.bytes().map(|b| (b - b'0') as u32).collect();
        let sum: u32 = d[..13].iter().rev().enumerate()
            .map(|(i, v)| if i % 2 == 0 { v * 3 } else { *v }).sum();
        if (10 - sum % 10) % 10 != d[13] {
            return Err("gtin: check digit does not match".into());
        }
        Ok(Gtin14(g))
    }
}
impl From<Gtin14> for String { fn from(g: Gtin14) -> String { g.0 } }
impl Gtin14 { pub fn as_str(&self) -> &str { &self.0 } }
