use serde_json::json;
use webflow_publish::audit::*;
use webflow_publish::shopify::*;

fn issue(raw: &str) -> Option<Issue> { classify(Some(raw), &[]).err().map(|f| f.issue) }

#[test]
fn barcode_audit_classifies() {
    assert_eq!(issue(""), Some(Issue::Missing));
    assert_eq!(issue("1.23457E+11"), Some(Issue::ScientificNotation));
    assert_eq!(issue("0 12345 67890 5"), Some(Issue::NotDigits));
    assert_eq!(issue("12345678905"), Some(Issue::LeadingZeroLost)); // 012345678905 is valid
    assert_eq!(issue("1234567"), Some(Issue::WrongLength));        // no padding makes it valid
    assert_eq!(issue("00012345678904"), Some(Issue::BadCheckDigit));
    assert_eq!(issue("000000000000"), Some(Issue::Placeholder));    // valid check digit, all zeros
    assert_eq!(issue("123456789012"), Some(Issue::Placeholder));
    assert_eq!(issue("213579246803"), Some(Issue::RestrictedPrefix)); // UPC number system 2 (in-store)
    assert_eq!(issue("413579246807"), Some(Issue::RestrictedPrefix)); // UPC 4
    assert_eq!(issue("2001357924689"), Some(Issue::RestrictedPrefix)); // EAN 200-299
    assert_eq!(classify(Some("9506000134352"), &[]).unwrap(), "09506000134352");
    assert_eq!(classify(Some("614141000036"), &[]).unwrap(), "00614141000036");
    // With your company prefix configured, someone else's (or a made-up) number is flagged.
    let mine = vec!["0614141".to_string()];
    assert!(classify(Some("614141000036"), &mine).is_ok());
    assert_eq!(classify(Some("9506000134352"), &mine).unwrap_err().issue, Issue::NotCompanyPrefix);
}

#[test]
fn barcode_audit_suggests_but_never_fixes() {
    let f = classify(Some("12345678905"), &[]).unwrap_err();
    assert!(f.suggestion.contains("Probably 012345678905"));
    assert!(f.suggestion.contains("not changed automatically"));
    let f = classify(Some(""), &[]).unwrap_err();
    assert!(f.suggestion.contains("Never make one up"));
}

#[test]
fn audit_rows_and_duplicates() {
    let row = |p: &str, v: &str, b: &[&str]| VariantRow { exempt: false, product_id: p.into(), variant_id: v.into(), sku: "S".into(), title: "T".into(),
        barcodes: b.iter().map(|s| s.to_string()).collect() };
    let rows = vec![row("P1", "V1", &["9506000134352"]), row("P2", "V2", &["09506000134352"]), // same GTIN, two products
                    row("P3", "V3", &[]), row("P4", "V4", &["bad", "614141000036"]),           // second barcode passes
                    row("P5", "V5a", &["614141000043"]), row("P5", "V5b", &["614141000043"])];  // same product: not a duplicate
    let (problems, by, _) = audit(&rows, &[]);
    assert_eq!(by.get("duplicate"), Some(&2));
    assert_eq!(by.get("missing"), Some(&1));
    assert_eq!(problems.len(), 3);
}

#[test]
fn barcode_join() {
    assert_eq!(barcode_candidates("00012345678905"), vec!["00012345678905", "0012345678905", "012345678905"]);
    assert_eq!(barcode_search("09506000134352"), "barcode:09506000134352 OR barcode:9506000134352");
    let v = json!([{"id":"gid://shopify/ProductVariant/1","product":{"id":"gid://shopify/Product/10"},"barcodes":{"nodes":[{"value":"012345678905"}]}},
                   {"id":"gid://shopify/ProductVariant/2","product":{"id":"gid://shopify/Product/10"},"barcodes":{"nodes":[{"value":"0012345678905"}]}}]);
    assert_eq!(match_product(&v, "00012345678905").unwrap(), Some("gid://shopify/Product/10".to_string()));
    let two = json!([{"product":{"id":"gid://shopify/Product/10"},"barcodes":{"nodes":[{"value":"012345678905"}]}},
                     {"product":{"id":"gid://shopify/Product/11"},"barcodes":{"nodes":[{"value":"012345678905"}]}}]);
    assert!(match_product(&two, "00012345678905").is_err());
    let none = json!([{"product":{"id":"gid://shopify/Product/12"},"barcodes":{"nodes":[{"value":"12345678905"}]}}]); // search hit, not this GTIN
    assert_eq!(match_product(&none, "00012345678905").unwrap(), None);
}

fn s(v: &[&str]) -> Vec<String> { v.iter().map(|x| x.to_string()).collect() }

#[test]
fn sync_only_removes_what_it_added() {
    // First sync: SAP already tagged "Stoneware"; we add "Gift", and the product isn't in "mugs" yet.
    let p = plan(&Want { published: true, tags: &s(&["Stoneware", "Gift"]), collection: Some("mugs") },
                 &Have { current_tags: &s(&["Stoneware", "SAP-import"]), in_desired_collection: false, prev_applied_tags: &[], prev_applied_collection: None });
    assert_eq!(p.tags_add, s(&["Gift"]));
    assert!(p.tags_remove.is_empty());
    assert_eq!(p.applied_tags, s(&["Gift"]));              // "Stoneware" was already there: not ours
    assert_eq!(p.add_to.as_deref(), Some("mugs"));
    assert_eq!(p.applied_collection.as_deref(), Some("mugs"));

    // Editor removes "Gift" and moves the item to "cups".
    let p = plan(&Want { published: true, tags: &s(&["Stoneware"]), collection: Some("cups") },
                 &Have { current_tags: &s(&["Stoneware", "SAP-import", "Gift"]), in_desired_collection: false,
                         prev_applied_tags: &s(&["Gift"]), prev_applied_collection: Some("mugs") });
    assert_eq!(p.tags_remove, s(&["Gift"]));
    assert_eq!(p.remove_from.as_deref(), Some("mugs"));
    assert_eq!(p.add_to.as_deref(), Some("cups"));

    // Unpublished: undo only our own changes; "Stoneware" and "SAP-import" stay.
    let p = plan(&Want { published: false, tags: &s(&["Stoneware"]), collection: Some("cups") },
                 &Have { current_tags: &s(&["Stoneware", "SAP-import"]), in_desired_collection: true,
                         prev_applied_tags: &[], prev_applied_collection: Some("cups") });
    assert!(p.tags_add.is_empty() && p.tags_remove.is_empty());
    assert_eq!(p.remove_from.as_deref(), Some("cups"));
    assert!(p.applied_collection.is_none());

    // Already in the collection before the sync: not ours, so never removed later.
    let p = plan(&Want { published: true, tags: &[], collection: Some("mugs") },
                 &Have { current_tags: &[], in_desired_collection: true, prev_applied_tags: &[], prev_applied_collection: None });
    assert!(p.add_to.is_none() && p.applied_collection.is_none());
}

#[test]
fn collection_selection_input() {
    let c = json!({"id":"gid://shopify/Collection/1","sources":[{"__typename":"CollectionSubCollectionsSource","id":"x"},
                                                              {"__typename":"CollectionConditionsSource","id":"gid://shopify/CollectionConditionsSource/9"}]});
    assert_eq!(conditions_source(&c).as_deref(), Some("gid://shopify/CollectionConditionsSource/9"));
    let i = selection_input("gid://shopify/Collection/1", "gid://shopify/CollectionConditionsSource/9", "gid://shopify/Product/10", true);
    assert_eq!(i["sourcesToUpdate"][0]["condition"]["inclusion"]["selectionsToAdd"][0]["productId"], "gid://shopify/Product/10");
}

#[test]
fn sku_in_the_barcode_field() {
    assert!(sku_in_barcode("2468136", "2468136"));                 // the SKU itself
    assert!(sku_in_barcode("0024681351", "2468135_ARLO_MOSS"));  // built from the SKU base
    assert!(sku_in_barcode("13579245", "1357924_ARLO_CEMENT"));
    assert!(!sku_in_barcode("00614141000036", "1357924_ARLO"));
    assert!(!sku_in_barcode("012345678905", "AB-12"));              // short SKU base: not matched
    // 2468136 padded to 02468136 passes the GTIN-8 check digit by chance: it must be reported
    // as the SKU, not as "leading zero lost" with a suggested GTIN.
    let row = VariantRow { exempt: false, product_id: "P".into(), variant_id: "V".into(), sku: "2468136".into(), title: "T".into(), barcodes: vec!["2468136".into()] };
    let (p, by, _) = audit(&[row], &[]);
    assert_eq!(p[0].issue, Issue::SkuInBarcode);
    assert_eq!(by.get("sku_in_barcode"), Some(&1));
    assert!(!p[0].suggestion.contains("Probably"));
}

#[test]
fn exempt_items_need_an_empty_barcode_not_a_gtin() {
    let row = |exempt: bool, b: &[&str]| VariantRow { exempt, product_id: "P".into(), variant_id: "V".into(), sku: "2468136".into(),
        title: "Rug".into(), barcodes: b.iter().map(|s| s.to_string()).collect() };
    let (p, by, ok) = audit(&[row(true, &[]), row(true, &["2468136"]), row(false, &[])], &[]);
    assert_eq!(ok, 1);                                      // exempt and empty: correct
    assert_eq!(by.get("exempt_has_barcode"), Some(&1));     // exempt, SKU in the field: clear it
    assert_eq!(by.get("missing"), Some(&1));                // not exempt, empty: a real gap
    assert!(p.iter().any(|x| x.suggestion.contains("identifier_exists = no")));
    let (_, by, _) = audit(&[row(true, &["9506000134352"])], &[]); // an exempt item with a real GTIN is fine
    assert!(by.is_empty());
}
