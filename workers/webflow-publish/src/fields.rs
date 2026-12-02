// Typed fields for a Webflow Collection item. Each type checks its rule when the
// JSON is parsed, so a bad value never reaches Xano. Rejected, never corrected.
// No regex crate: the checks are plain character tests, which keeps the Worker small.
use serde::{Deserialize, Serialize};

macro_rules! text_type {
    ($name:ident, $check:expr) => {
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);
        impl TryFrom<String> for $name {
            type Error = String;
            fn try_from(s: String) -> Result<Self, Self::Error> {
                let check: fn(&str) -> Result<(), String> = $check;
                check(&s).map(|_| $name(s))
            }
        }
        impl From<$name> for String { fn from(v: $name) -> String { v.0 } }
        impl $name { pub fn as_str(&self) -> &str { &self.0 } }
    };
}

/// Webflow ids (item, collection, site): 24 lowercase hex characters.
pub fn check_webflow_id(s: &str) -> Result<(), String> {
    if s.len() == 24 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) { Ok(()) }
    else { Err("webflow_id: must be 24 lowercase hex characters".into()) }
}

/// Slug: ^[a-z0-9]+(-[a-z0-9]+)*$, at most 256 characters. Capitals or spaces are refused, not lowercased.
pub fn check_slug(s: &str) -> Result<(), String> {
    let ok_chars = s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    let ok_dashes = !s.starts_with('-') && !s.ends_with('-') && !s.contains("--");
    if !s.is_empty() && s.len() <= 256 && ok_chars && ok_dashes { Ok(()) }
    else { Err("slug: lowercase letters, digits and single hyphens, 1 to 256 characters".into()) }
}

/// Name: 1 to 256 characters (Unicode characters, not bytes), not only spaces, no control characters.
pub fn check_name(s: &str) -> Result<(), String> {
    let n = s.chars().count();
    if n == 0 || n > 256 || s.trim().is_empty() { return Err("name: 1 to 256 characters".into()); }
    if s.chars().any(|c| c.is_control()) { return Err("name: no control characters".into()); }
    Ok(())
}

/// ISO 8601 date-time with a zone: YYYY-MM-DDTHH:MM:SS(.fraction)?(Z|+HH:MM|-HH:MM).
pub fn check_timestamp(s: &str) -> Result<(), String> {
    let err = || Err("last_published: ISO 8601 with a time zone, e.g. 2026-12-01T23:40:00.000Z".into());
    let b = s.as_bytes();
    if b.len() < 20 { return err(); }
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if !(digits(0..4) && b[4] == b'-' && digits(5..7) && b[7] == b'-' && digits(8..10) && b[10] == b'T'
        && digits(11..13) && b[13] == b':' && digits(14..16) && b[16] == b':' && digits(17..19)) { return err(); }
    let num = |r: std::ops::Range<usize>| s[r].parse::<u32>().unwrap_or(99);
    if !(1..=12).contains(&num(5..7)) || !(1..=31).contains(&num(8..10)) || num(11..13) > 23 || num(14..16) > 59 || num(17..19) > 60 {
        return err();
    }
    let mut i = 19;
    if b[i] == b'.' {
        let start = i + 1;
        i = start;
        while i < b.len() && b[i].is_ascii_digit() { i += 1; }
        if i == start || i - start > 9 { return err(); }
    }
    let zone = &s[i..];
    let zb = zone.as_bytes();
    let offset_ok = zb.len() == 6 && (zb[0] == b'+' || zb[0] == b'-') && zb[1..3].iter().all(u8::is_ascii_digit)
        && zb[3] == b':' && zb[4..6].iter().all(u8::is_ascii_digit);
    if zone == "Z" || offset_ok { Ok(()) } else { err() }
}

text_type!(WebflowId, check_webflow_id);
text_type!(Slug, check_slug);
text_type!(Name, check_name);
text_type!(Timestamp, check_timestamp);

/// MPN or brand: 1 to 70 characters (Google Merchant's limit), not only spaces, no control characters.
pub fn check_short_text(field: &str, s: &str) -> Result<(), String> {
    let n = s.chars().count();
    if n == 0 || n > 70 || s.trim().is_empty() || s.chars().any(|c| c.is_control()) {
        return Err(format!("{field}: 1 to 70 characters, no control characters"));
    }
    Ok(())
}
fn check_mpn(s: &str) -> Result<(), String> { check_short_text("mpn", s) }
fn check_brand(s: &str) -> Result<(), String> { check_short_text("brand", s) }
text_type!(Mpn, check_mpn);
text_type!(Brand, check_brand);

/// Why an item legitimately has no GTIN. Anything else is a missing GTIN, not an exemption.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GtinExemption { MadeToOrder, OneOfAKind }

impl TryFrom<String> for GtinExemption {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        match s.as_str() {
            "made_to_order" => Ok(GtinExemption::MadeToOrder),
            "one_of_a_kind" => Ok(GtinExemption::OneOfAKind),
            _ => Err("gtin-exemption: made_to_order or one_of_a_kind".into()),
        }
    }
}
impl<'de> Deserialize<'de> for GtinExemption {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        GtinExemption::try_from(String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}
impl GtinExemption {
    pub fn as_str(&self) -> &'static str { match self { GtinExemption::MadeToOrder => "made_to_order", GtinExemption::OneOfAKind => "one_of_a_kind" } }
}

/// The identity rule: a valid GTIN, or an explicit exemption, never both and never neither.
/// An MPN needs the brand it belongs to (an MPN is only unique within its brand).
pub fn check_identity(has_gtin: bool, exemption: Option<GtinExemption>, has_mpn: bool, has_brand: bool) -> Result<(), String> {
    match (has_gtin, exemption) {
        (true, Some(_)) => return Err("gtin and gtin-exemption are both set: an item with a GTIN isn't exempt".into()),
        (false, None) => return Err("gtin: required, or set gtin-exemption (made_to_order or one_of_a_kind)".into()),
        _ => {}
    }
    if has_mpn && !has_brand { return Err("brand: required with an mpn".into()); }
    Ok(())
}

/// Webflow may send an empty Plain text field as "" or null: both mean "not set".
pub fn empty_as_none<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where D: serde::Deserializer<'de>, T: TryFrom<String, Error = String> {
    match Option::<String>::deserialize(d)? {
        None => Ok(None),
        Some(s) if s.is_empty() => Ok(None),
        Some(s) => T::try_from(s).map(Some).map_err(serde::de::Error::custom),
    }
}
