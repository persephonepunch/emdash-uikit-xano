// The Shopify side of the join: find the product by its GTIN barcode, then work out exactly
// which tags and which collection membership to add or remove. The sync only ever removes
// what it added itself (tracked in Xano), never a tag or collection that was already there.
use std::collections::BTreeSet;
use crate::gtin::Gtin14;

pub const API_VERSION: &str = "2026-10";

/// Ways the same GTIN may be stored as a barcode: 14 digits, and with leading zeros removed
/// down to GTIN-13, UPC-A (12) and GTIN-8.
pub fn barcode_candidates(gtin14: &str) -> Vec<String> {
    let mut out = vec![gtin14.to_string()];
    for len in [13usize, 12, 8] {
        let cut = 14 - len;
        if gtin14[..cut].bytes().all(|b| b == b'0') { out.push(gtin14[cut..].to_string()); }
    }
    out
}

pub fn barcode_search(gtin14: &str) -> String {
    barcode_candidates(gtin14).iter().map(|c| format!("barcode:{c}")).collect::<Vec<_>>().join(" OR ")
}

/// From the variants the search returned, the one product whose barcode really is this GTIN.
/// None if no match; an error if the GTIN is on more than one product (the join is ambiguous).
pub fn match_product(variants: &serde_json::Value, gtin14: &str) -> Result<Option<String>, String> {
    let mut products = BTreeSet::new();
    for v in variants.as_array().into_iter().flatten() {
        let pid = v.pointer("/product/id").and_then(|p| p.as_str()).unwrap_or("");
        let codes = v.pointer("/barcodes/nodes").and_then(|n| n.as_array()).cloned().unwrap_or_default();
        let hit = codes.iter().filter_map(|c| c.get("value").and_then(|x| x.as_str()))
            .any(|b| Gtin14::try_from(b.to_string()).map(|g| g.as_str() == gtin14).unwrap_or(false));
        if hit && !pid.is_empty() { products.insert(pid.to_string()); }
    }
    match products.len() {
        0 => Ok(None),
        1 => Ok(products.into_iter().next()),
        n => Err(format!("gtin {gtin14} is on {n} products; the join is ambiguous, fix the duplicate barcodes first")),
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub tags_add: Vec<String>,
    pub tags_remove: Vec<String>,
    /// Tags the sync owns after this run (to store in Xano).
    pub applied_tags: Vec<String>,
    pub add_to: Option<String>,
    pub remove_from: Option<String>,
    /// Collection the sync owns membership of after this run.
    pub applied_collection: Option<String>,
}

pub struct Want<'a> {
    pub published: bool,
    pub tags: &'a [String],
    pub collection: Option<&'a str>,
}

pub struct Have<'a> {
    pub current_tags: &'a [String],
    pub in_desired_collection: bool,
    pub prev_applied_tags: &'a [String],
    pub prev_applied_collection: Option<&'a str>,
}

pub fn plan(want: &Want, have: &Have) -> Plan {
    let key = |s: &String| s.to_lowercase();
    let desired: Vec<String> = if want.published { want.tags.to_vec() } else { vec![] };
    let desired_k: BTreeSet<String> = desired.iter().map(key).collect();
    let current_k: BTreeSet<String> = have.current_tags.iter().map(key).collect();
    let prev_k: BTreeSet<String> = have.prev_applied_tags.iter().map(key).collect();

    let tags_add: Vec<String> = desired.iter().filter(|t| !current_k.contains(&key(t))).cloned().collect();
    let tags_remove: Vec<String> = have.prev_applied_tags.iter()
        .filter(|t| !desired_k.contains(&key(t)) && current_k.contains(&key(t))).cloned().collect();
    let mut applied_tags: Vec<String> = desired.iter().filter(|t| prev_k.contains(&key(t))).cloned().collect();
    applied_tags.extend(tags_add.iter().cloned());

    let want_coll = if want.published { want.collection } else { None };
    let remove_from = match (have.prev_applied_collection, want_coll) {
        (Some(prev), w) if Some(prev) != w => Some(prev.to_string()),
        _ => None,
    };
    let add_to = match want_coll {
        Some(c) if !have.in_desired_collection => Some(c.to_string()),
        _ => None,
    };
    let applied_collection = match want_coll {
        Some(c) if add_to.is_some() || have.prev_applied_collection == Some(c) => Some(c.to_string()),
        _ => None,
    };
    Plan { tags_add, tags_remove, applied_tags, add_to, remove_from, applied_collection }
}

pub const FIND_BY_BARCODE: &str = "query FindByBarcode($q: String!) { productVariants(first: 20, query: $q) { nodes { id product { id } barcodes(first: 20) { nodes { value } } } } }";
pub const PRODUCT_TAGS: &str = "query ProductTags($id: ID!) { product(id: $id) { id tags } }";
pub const COLLECTION: &str = "query CollectionByHandle($h: String!, $p: ID!) { collectionByIdentifier(identifier: { handle: $h }) { id handle hasProduct(id: $p) sources { __typename id } } }";
pub const TAGS_ADD: &str = "mutation TagsAdd($id: ID!, $tags: [String!]!) { tagsAdd(id: $id, tags: $tags) { userErrors { field message } } }";
pub const TAGS_REMOVE: &str = "mutation TagsRemove($id: ID!, $tags: [String!]!) { tagsRemove(id: $id, tags: $tags) { userErrors { field message } } }";
pub const COLLECTION_UPDATE: &str = "mutation CollectionSelections($c: CollectionUpdateInput!) { collectionUpdate(collection: $c) { userErrors { field message } } }";
pub const AUDIT_PAGE: &str = "query AuditPage($after: String) { productVariants(first: 100, after: $after) { pageInfo { hasNextPage endCursor } nodes { id sku title product { id title productType tags vendor } barcodes(first: 5) { nodes { value } } } } }";

/// collectionUpdate input adding or removing one product as a selection on a conditions source.
pub fn selection_input(collection_id: &str, source_id: &str, product_id: &str, add: bool) -> serde_json::Value {
    let sel = serde_json::json!([{ "productId": product_id }]);
    let inclusion = if add { serde_json::json!({ "selectionsToAdd": sel }) } else { serde_json::json!({ "selectionsToRemove": sel }) };
    serde_json::json!({ "id": collection_id, "sourcesToUpdate": [{ "condition": { "id": source_id, "inclusion": inclusion } }] })
}

/// The first conditions source of a collection: where a manual selection goes.
pub fn conditions_source(collection: &serde_json::Value) -> Option<String> {
    collection.get("sources")?.as_array()?.iter()
        .find(|s| s.get("__typename").and_then(|t| t.as_str()) == Some("CollectionConditionsSource"))
        .and_then(|s| s.get("id")).and_then(|i| i.as_str()).map(str::to_string)
}
