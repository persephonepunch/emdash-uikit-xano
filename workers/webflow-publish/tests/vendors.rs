use std::collections::BTreeMap;
use webflow_publish::vendors::{key, vendor_variants};

fn counts(v: &[(&str, u32)]) -> BTreeMap<String, u32> { v.iter().map(|(n, c)| (n.to_string(), *c)).collect() }

#[test]
fn case_and_punctuation_are_one_vendor() {
    assert_eq!(key("  Flos "), "flos");
    assert_eq!(key("abc-DNA"), "abc dna");
    let g = vendor_variants(&counts(&[("abcDNA", 40), ("abcdna", 3), ("Flos", 12), ("flos", 30)]));
    assert_eq!(g.len(), 2);
    assert_eq!(g[0].suggested, "abcDNA");
    assert_eq!(g[1].suggested, "flos", "the most-used spelling is suggested, whatever its case");
    assert_eq!(g[1].names.len(), 2);
}

#[test]
fn a_short_name_that_starts_a_longer_one_is_grouped() {
    let g = vendor_variants(&counts(&[("Hawkins", 5), ("Hawkins New York", 80), ("HAWKINS NEW YORK", 2)]));
    assert_eq!(g.len(), 1);
    assert_eq!(g[0].suggested, "Hawkins New York");
    assert_eq!(g[0].names.iter().map(|s| s.products).sum::<u32>(), 87);
}

#[test]
fn different_vendors_stay_apart() {
    // A prefix must end on a word: "Flo" doesn't start "Flos"
    let g = vendor_variants(&counts(&[("Flo", 2), ("Flos", 9), ("McCreary", 20), ("Hawkins New York", 4)]));
    assert!(g.is_empty(), "{g:?}");
}

#[test]
fn blank_vendors_are_ignored() {
    let g = vendor_variants(&counts(&[("", 7), ("  ", 1), ("-", 1)]));
    assert!(g.is_empty());
}
