//! Vendor names that are probably one vendor spelled several ways (abcDNA / abcdna, Flos / flos,
//! Hawkins / Hawkins New York). A migrated catalogue picks these up from every system it passed
//! through; Google Merchant and Amazon then see several brands. The audit only lists them, with a
//! suggestion (the shortest name, capitalized): a person decides, because a short name that starts
//! a longer one is usually, not always, the same vendor.

use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Spelling { pub name: String, pub products: u32 }

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VendorGroup {
    /// Every spelling seen, most products first
    pub names: Vec<Spelling>,
    /// What the others would be changed to: the shortest name in the group, capitalized if it is
    /// ever written that way (see `suggest`)
    pub suggested: String,
}

/// Lower case, letters and digits only, words separated by one space.
pub fn key(name: &str) -> String {
    name.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// True when `short`'s words are the first words of `long` ("hawkins" and "hawkins new york").
fn word_prefix(short: &str, long: &str) -> bool {
    long.len() > short.len() && long.starts_with(short) && long.as_bytes()[short.len()] == b' '
}

/// The suggestion: among the spellings of the shortest name in the group (`Hawkins`, not
/// `Hawkins New York`; `abc co-create`, not one collaboration's longer name), prefer the one with
/// the most words starting with a capital, then any capital at all (`abcDNA` over `abcdna`), then
/// the most products.
fn suggest(names: &[Spelling]) -> String {
    let shortest = names.iter().map(|s| key(&s.name)).min_by_key(|k| (k.len(), k.clone())).unwrap_or_default();
    let caps = |n: &str| n.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().next().is_some_and(char::is_uppercase)).count();
    names.iter().filter(|s| key(&s.name) == shortest)
        .max_by(|a, b| caps(&a.name).cmp(&caps(&b.name))
            .then(a.name.chars().any(char::is_uppercase).cmp(&b.name.chars().any(char::is_uppercase)))
            .then(a.products.cmp(&b.products))
            .then(b.name.cmp(&a.name)))
        .map(|s| s.name.clone()).unwrap_or_default()
}

/// `counts` is vendor name → number of products. Returns only groups with two or more spellings.
pub fn vendor_variants(counts: &BTreeMap<String, u32>) -> Vec<VendorGroup> {
    // 1. Same key: case, punctuation and spacing differences
    let mut by_key: BTreeMap<String, Vec<Spelling>> = BTreeMap::new();
    for (name, &n) in counts {
        let k = key(name);
        if k.is_empty() { continue; }
        by_key.entry(k).or_default().push(Spelling { name: name.clone(), products: n });
    }
    // 2. Join a key to the shortest key that is its word prefix (keys sort so a prefix comes first)
    let keys: Vec<String> = by_key.keys().cloned().collect();
    let mut root: BTreeMap<String, String> = BTreeMap::new();
    for k in &keys {
        let r = keys.iter().filter(|s| word_prefix(s, k)).min_by_key(|s| s.len()).cloned().unwrap_or_else(|| k.clone());
        root.insert(k.clone(), r);
    }
    let mut groups: BTreeMap<String, Vec<Spelling>> = BTreeMap::new();
    for (k, names) in by_key { groups.entry(root[&k].clone()).or_default().extend(names); }

    let mut out: Vec<VendorGroup> = groups.into_values()
        .filter(|g| g.len() > 1)
        .map(|mut names| {
            names.sort_by(|a, b| b.products.cmp(&a.products).then(a.name.cmp(&b.name)));
            VendorGroup { suggested: suggest(&names), names }
        })
        .collect();
    out.sort_by(|a, b| a.suggested.to_lowercase().cmp(&b.suggested.to_lowercase()));
    out
}
