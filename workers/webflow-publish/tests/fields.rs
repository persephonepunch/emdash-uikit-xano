use webflow_publish::fields::*;
use webflow_publish::webhook::{Item, ProductFields};

#[test]
fn webflow_id() {
    assert!(check_webflow_id("64f1a2b3c4d5e6f708192a3b").is_ok());
    assert!(check_webflow_id("64F1A2B3C4D5E6F708192A3B").is_err()); // upper case
    assert!(check_webflow_id("64f1a2b3c4d5e6f708192a3").is_err());  // 23 characters
    assert!(check_webflow_id("64f1a2b3c4d5e6f708192a3g").is_err()); // not hex
    assert!(check_webflow_id("").is_err());
}

#[test]
fn slug() {
    assert!(check_slug("blue-mug-12oz").is_ok());
    assert!(check_slug("a").is_ok());
    assert!(check_slug(&"a".repeat(256)).is_ok());
    for bad in ["Blue-Mug", "blue mug", "blue--mug", "-blue", "blue-", "blue_mug", "café", "", &"a".repeat(257)] {
        assert!(check_slug(bad).is_err(), "{bad}");
    }
}

#[test]
fn name() {
    assert!(check_name("Blue mug, 12 oz").is_ok());
    assert!(check_name("Café crème 咖啡").is_ok());
    assert!(check_name(&"é".repeat(256)).is_ok()); // 256 characters, 512 bytes
    assert!(check_name(&"é".repeat(257)).is_err());
    assert!(check_name("").is_err());
    assert!(check_name("   ").is_err());
    assert!(check_name("tab\there").is_err());
}

#[test]
fn timestamp() {
    for ok in ["2026-12-01T23:40:00Z", "2026-12-01T23:40:00.560Z", "2026-12-01T23:40:00+01:00", "2026-12-01T23:40:00.123456789-05:00"] {
        assert!(check_timestamp(ok).is_ok(), "{ok}");
    }
    for bad in ["2026-12-01", "2026-12-01T23:40:00", "12/01/2026 23:40", "2026-13-01T00:00:00Z", "2026-12-01T24:00:00Z",
                "2026-12-01T23:40:00.Z", "2026-12-01T23:40:00+0100", ""] {
        assert!(check_timestamp(bad).is_err(), "{bad}");
    }
}

#[test]
fn item_parses_only_when_every_field_passes() {
    let good = r#"{"id":"64f1a2b3c4d5e6f708192a3b","lastPublished":"2026-12-01T23:40:00.560Z",
                   "fieldData":{"name":"Blue mug","slug":"blue-mug","gtin":"00012345678905",
                   "hero-image":{"fileId":"64f1a2b3c4d5e6f708192a3d","url":"https://cdn.prod.website-files.com/x/mug.jpg","alt":"Blue mug on a desk"}}}"#;
    let item: Item = serde_json::from_str(good).unwrap();
    assert_eq!(item.field_data.slug.as_str(), "blue-mug");
    assert_eq!(item.field_data.gtin.as_ref().unwrap().as_str(), "00012345678905");
    for (from, to) in [("blue-mug", "Blue Mug"), ("Blue mug", ""), ("64f1a2b3c4d5e6f708192a3b", "abc"),
                       ("2026-12-01T23:40:00.560Z", "12/01/2026")] {
        let bad = good.replace(from, to);
        assert!(serde_json::from_str::<Item>(&bad).is_err(), "{from} -> {to}");
    }
    let no_date = good.replace(r#""lastPublished":"2026-12-01T23:40:00.560Z","#, r#""lastPublished":null,"#);
    assert!(serde_json::from_str::<Item>(&no_date).is_ok()); // never published: allowed
    let r: Result<ProductFields, _> = serde_json::from_str(r#"{"name":"a","slug":"a","gtin":"00012345678905","hero-image":{"url":"https://h.example/a.jpg","alt":"A"}}"#);
    assert!(r.is_ok());
}

#[test]
fn item_identity_rule() {
    let base = r#"{"id":"64f1a2b3c4d5e6f708192a3b","lastPublished":null,"fieldData":{"name":"Rug","slug":"rug",
        "hero-image":{"url":"https://cdn.prod.website-files.com/r.jpg","alt":"Hand-knotted rug"}__X__}}"#;
    let item = |extra: &str| serde_json::from_str::<Item>(&base.replace("__X__", extra)).map(|i| i.field_data.check());
    assert!(item(r#","gtin":"00012345678905""#).unwrap().is_ok());
    assert!(item(r#","gtin-exemption":"one_of_a_kind""#).unwrap().is_ok());
    assert!(item(r#","gtin":"","gtin-exemption":"one_of_a_kind""#).unwrap().is_ok());  // empty field = not set
    assert!(item("").unwrap().is_err());                                                   // neither
    assert!(item(r#","gtin":"00012345678905","gtin-exemption":"made_to_order""#).unwrap().is_err()); // both
    assert!(item(r#","gtin-exemption":"made_to_order","mpn":"M-1""#).unwrap().is_err());  // mpn without brand
    assert!(item(r#","gtin-exemption":"made_to_order","mpn":"M-1","brand":"McCreary""#).unwrap().is_ok());
    assert!(item(r#","gtin-exemption":"maybe""#).is_err());                                // not a real reason
    assert!(item(&format!(r#","gtin-exemption":"made_to_order","mpn":"{}","brand":"B""#, "x".repeat(71))).is_err());
}
