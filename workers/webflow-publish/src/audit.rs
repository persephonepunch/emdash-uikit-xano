// Barcode audit: which Shopify variants need their barcode cleaned before it can feed
// Amazon (ASIN matching), Google Merchant or an agent (UCP). Read-only: it reports what is
// wrong and what to check; it never changes or invents a barcode.
//
// A made-up number can still pass the check digit, so three checks look past it:
// restricted or coupon ranges, placeholder patterns, and (when configured) whether the
// number sits under your own GS1 company prefix. Only GS1 (Verified by GS1) can confirm a
// GTIN is licensed; this audit flags suspects.
use std::collections::{BTreeMap, BTreeSet};
use serde::Serialize;
use crate::gtin::Gtin14;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Issue {
    Missing, ExemptHasBarcode, SkuInBarcode, NotDigits, ScientificNotation, WrongLength, LeadingZeroLost, BadCheckDigit,
    Placeholder, RestrictedPrefix, NotCompanyPrefix, Duplicate,
}

impl Issue {
    pub fn as_str(&self) -> &'static str {
        match self {
            Issue::Missing => "missing", Issue::ExemptHasBarcode => "exempt_has_barcode", Issue::SkuInBarcode => "sku_in_barcode", Issue::NotDigits => "not_digits", Issue::ScientificNotation => "scientific_notation",
            Issue::WrongLength => "wrong_length", Issue::LeadingZeroLost => "leading_zero_lost", Issue::BadCheckDigit => "bad_check_digit",
            Issue::Placeholder => "placeholder", Issue::RestrictedPrefix => "restricted_prefix",
            Issue::NotCompanyPrefix => "not_company_prefix", Issue::Duplicate => "duplicate",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding { pub issue: Issue, pub suggestion: String }

fn f(issue: Issue, s: impl Into<String>) -> Finding { Finding { issue, suggestion: s.into() } }

const NO_GTIN: &str = "No GTIN. Get the real one from the manufacturer or license numbers from GS1. For own-brand or custom items with no GTIN, use Google Merchant's identifier_exists = no and Amazon's GTIN exemption. Never make one up.";

/// Classify one barcode as stored. Ok gives the GTIN-14 (used for the duplicate check).
/// `company_prefixes` are your GS1 company prefixes in GTIN-13 form (e.g. "0614141"); empty skips that check.
pub fn classify(raw: Option<&str>, company_prefixes: &[String]) -> Result<String, Finding> {
    let s = raw.map(str::trim).unwrap_or("");
    if s.is_empty() { return Err(f(Issue::Missing, NO_GTIN)); }
    let lower = s.to_ascii_lowercase();
    if lower.contains('e') && lower.chars().all(|c| c.is_ascii_digit() || matches!(c, 'e' | '.' | '+' | '-')) {
        return Err(f(Issue::ScientificNotation, "Saved through a spreadsheet as a number (e.g. 1.23457E+11): the original digits are lost. Re-export from the source system with the column as text."));
    }
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
        let hint = if !digits.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == ' ' || c == '-') {
            format!(" Without the spaces or hyphens it would be {digits}; check that against the source.")
        } else { String::new() };
        return Err(f(Issue::NotDigits, format!("Contains characters other than digits.{hint}")));
    }
    let n = s.len();
    if !matches!(n, 8 | 12 | 13 | 14) {
        for pad in 1..=3 {
            let padded = format!("{}{}", "0".repeat(pad), s);
            if matches!(padded.len(), 8 | 12 | 13 | 14) && Gtin14::try_from(padded.clone()).is_ok() {
                return Err(f(Issue::LeadingZeroLost, format!("Probably {padded}: leading zero(s) dropped when it was stored as a number. Confirm against the source; it is not changed automatically.")));
            }
        }
        return Err(f(Issue::WrongLength, format!("{n} digits. A GTIN has 8, 12, 13 or 14.")));
    }
    let g = match Gtin14::try_from(s.to_string()) {
        Ok(g) => g.as_str().to_string(),
        Err(_) => return Err(f(Issue::BadCheckDigit, "The check digit doesn't match: mistyped, truncated or made up. Check it against the product's packaging or the supplier.")),
    };
    // From here the number is well-formed; look for signs it was made up.
    let body = &g[1..13]; // GTIN-13 view without its check digit
    let distinct: BTreeSet<char> = body.trim_start_matches('0').chars().collect();
    if distinct.len() <= 1 || body.contains("123456789") || body.contains("987654321") {
        return Err(f(Issue::Placeholder, "Looks like a placeholder (repeated or counting digits). Replace it with the real GTIN, or mark the item as having none."));
    }
    if n != 8 {
        let g13 = &g[1..]; // GTIN-13 view (or GTIN-14 after the indicator digit)
        let restricted = g13.starts_with("02") || g13.starts_with("04") || g13.starts_with("05")
            || g13.starts_with('2') || g13.starts_with("98") || g13.starts_with("99");
        if restricted {
            return Err(f(Issue::RestrictedPrefix, "In a restricted or coupon range (UPC 2, 4 or 5; EAN 2, 98 or 99): for in-store or internal use, not accepted by Amazon or Google Merchant. Typical of numbers generated inside an ERP or WMS."));
        }
        if !company_prefixes.is_empty() && !company_prefixes.iter().any(|p| g13.starts_with(p.as_str())) {
            return Err(f(Issue::NotCompanyPrefix, "Not under your GS1 company prefix: either another brand's product (check the supplier) or a made-up number. Verify with Verified by GS1."));
        }
    }
    Ok(g)
}

/// The SKU, or a number built from it, sitting in the barcode field: an ERP or WMS item
/// number (SAP material, JDA item) is not a GTIN, even when it happens to pass a check digit.
/// Matches the whole SKU, or the SKU's leading run of 5+ digits inside the barcode
/// (e.g. SKU 2468135_ARLO_MOSS and barcode 0024681351).
pub fn sku_in_barcode(barcode: &str, sku: &str) -> bool {
    let (b, s) = (barcode.trim(), sku.trim());
    if b.is_empty() || s.is_empty() { return false; }
    if b.eq_ignore_ascii_case(s) { return true; }
    let base: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    base.len() >= 5 && b.contains(&base)
}

const EXEMPT_HAS_BARCODE: &str = "Made to order or one of a kind: no GTIN is expected, but the barcode field holds something (usually the SKU). Clear it, and mark the product as custom: Google Merchant identifier_exists = no, Amazon GTIN exemption; send brand + MPN if the maker has a model number.";

const SKU_IN_BARCODE: &str = "This is the SKU (or a number built from it), not a GTIN: the item number from SAP or JDA was put in the barcode field. Don't pad or repair it. Clear it, then add the real GTIN from the supplier or GS1, or mark the item as having none.";

#[derive(Debug, Clone)]
pub struct VariantRow { pub exempt: bool, pub product_id: String, pub variant_id: String, pub sku: String, pub title: String, pub barcodes: Vec<String> }

#[derive(Debug, Clone, Serialize)]
pub struct Problem {
    pub shopify_product_id: String, pub shopify_variant_id: String, pub sku: String, pub title: String,
    pub barcode_raw: String, pub issue: Issue, pub suggestion: String,
}

/// Audit every variant. A variant passes if one of its barcodes passes. Then the same GTIN
/// on more than one product is a duplicate (variants of one product may share nothing).
/// Also returns how many exempt variants (made to order, one of a kind) are correct: no barcode.
pub fn audit(rows: &[VariantRow], company_prefixes: &[String]) -> (Vec<Problem>, BTreeMap<&'static str, u32>, u32) {
    let mut problems = Vec::new();
    let mut ok: BTreeMap<String, Vec<&VariantRow>> = BTreeMap::new();
    let mut exempt_ok = 0;
    for r in rows {
        if r.exempt {
            // No GTIN is expected. Empty is correct; a real GTIN is still checked for duplicates;
            // anything else in the field (usually the SKU) should be cleared.
            if r.barcodes.iter().all(|b| b.trim().is_empty()) { exempt_ok += 1; continue; }
            if let Some(g) = r.barcodes.iter().find_map(|b| classify(Some(b), company_prefixes).ok()) {
                ok.entry(g).or_default().push(r);
                continue;
            }
            problems.push(Problem { shopify_product_id: r.product_id.clone(), shopify_variant_id: r.variant_id.clone(),
                sku: r.sku.clone(), title: r.title.clone(), barcode_raw: r.barcodes[0].clone(), issue: Issue::ExemptHasBarcode,
                suggestion: EXEMPT_HAS_BARCODE.to_string() });
            continue;
        }
        let mut first_err: Option<(String, Finding)> = None;
        let mut passed = None;
        if r.barcodes.is_empty() { first_err = Some((String::new(), f(Issue::Missing, NO_GTIN))); }
        for b in &r.barcodes {
            if sku_in_barcode(b, &r.sku) {
                if first_err.is_none() { first_err = Some((b.clone(), f(Issue::SkuInBarcode, SKU_IN_BARCODE))); }
                continue;
            }
            match classify(Some(b), company_prefixes) {
                Ok(g) => { passed = Some(g); break; }
                Err(e) => if first_err.is_none() { first_err = Some((b.clone(), e)) },
            }
        }
        match passed {
            Some(g) => ok.entry(g).or_default().push(r),
            None => if let Some((raw, e)) = first_err {
                problems.push(Problem { shopify_product_id: r.product_id.clone(), shopify_variant_id: r.variant_id.clone(),
                    sku: r.sku.clone(), title: r.title.clone(), barcode_raw: raw, issue: e.issue, suggestion: e.suggestion });
            },
        }
    }
    for (g, vs) in &ok {
        let products: BTreeSet<&str> = vs.iter().map(|v| v.product_id.as_str()).collect();
        if products.len() > 1 {
            for v in vs {
                problems.push(Problem { shopify_product_id: v.product_id.clone(), shopify_variant_id: v.variant_id.clone(),
                    sku: v.sku.clone(), title: v.title.clone(), barcode_raw: g.clone(), issue: Issue::Duplicate,
                    suggestion: format!("The same GTIN is on {} products. One GTIN identifies one trade item; keep it on the right product and find the real GTIN for the others.", products.len()) });
            }
        }
    }
    let mut by_issue = BTreeMap::new();
    for p in &problems { *by_issue.entry(p.issue.as_str()).or_insert(0) += 1; }
    (problems, by_issue, exempt_ok)
}
