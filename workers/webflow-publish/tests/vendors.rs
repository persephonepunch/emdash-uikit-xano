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
    assert_eq!(g[1].suggested, "Flos", "the capitalized spelling wins over the more-used lowercase one");
    assert_eq!(g[1].names.len(), 2);
}

#[test]
fn a_short_name_that_starts_a_longer_one_is_grouped() {
    let g = vendor_variants(&counts(&[("Hawkins", 5), ("Hawkins New York", 80), ("HAWKINS NEW YORK", 2)]));
    assert_eq!(g.len(), 1);
    assert_eq!(g[0].suggested, "Hawkins", "the shortest name is suggested");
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

#[test]
fn suggestion_is_the_shortest_name_capitalized() {
    // From a real audit: two collaborations under one label
    let g = vendor_variants(&counts(&[("abc co-create danielle bhavya winter", 18), ("Abc Co-Create Eskayel", 11),
        ("abc Co-Create x Eskayel", 4), ("abc co-create", 3)]));
    assert_eq!(g[0].suggested, "abc co-create", "only one spelling of the shortest name exists, so it is kept as written");
    let g = vendor_variants(&counts(&[("abcDNA", 283), ("abcdna", 79), ("abcdna terra", 4)]));
    assert_eq!(g[0].suggested, "abcDNA", "any capital beats none");
    let g = vendor_variants(&counts(&[("anke drechsel", 47), ("Anke Drechsel", 8)]));
    assert_eq!(g[0].suggested, "Anke Drechsel");
    let g = vendor_variants(&counts(&[("missoni home", 38), ("missoni", 2)]));
    assert_eq!(g[0].suggested, "missoni", "shortest, even when it has fewer products");
}
