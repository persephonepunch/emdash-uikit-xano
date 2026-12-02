use serde_json::json;
use webflow_publish::fields::WebflowId;
use webflow_publish::form::parse_form;
use webflow_publish::joins::*;

fn good() -> serde_json::Map<String, serde_json::Value> {
    json!({"name":"Blue mug","slug":"blue-mug","gtin":"012345678905","description":"Hand-thrown.",
           "hero_image":"https://cdn.prod.website-files.com/f/mug.jpg","hero_alt":"Blue mug on a desk",
           "more_image_1":"https://cdn.prod.website-files.com/f/top.jpg","more_alt_1":"From above",
           "category":"mugs"}).as_object().unwrap().clone()
}

#[test]
fn onboarding_form() {
    let d = parse_form(&good()).unwrap();
    assert_eq!(d.gtin.as_ref().unwrap().as_str(), "00012345678905"); // padded
    assert_eq!(d.more.len(), 1);
    let item = d.webflow_item(Some("64f1a2b3c4d5e6f708192a3e"));
    assert_eq!(item["isDraft"], true);
    assert_eq!(item["fieldData"]["hero-image"]["alt"], "Blue mug on a desk");
    assert_eq!(item["fieldData"]["description"], "<p>Hand-thrown.</p>");
    assert_eq!(item["fieldData"]["category"], "64f1a2b3c4d5e6f708192a3e");

    let mut m = good(); m.insert("gtin".into(), json!(12345678905u64));
    assert_eq!(parse_form(&m).unwrap_err(), "gtin: must be text");
    let mut m = good(); m.remove("hero_alt");
    assert_eq!(parse_form(&m).unwrap_err(), "hero_alt: required");
    let mut m = good(); m.remove("more_alt_1");
    assert_eq!(parse_form(&m).unwrap_err(), "more_alt_1: required when more_image_1 is set");
    let mut m = good(); m.insert("price".into(), json!("9"));
    assert_eq!(parse_form(&m).unwrap_err(), "form: unknown field price");
    let mut m = good(); m.insert("slug".into(), json!("Blue Mug"));
    assert!(parse_form(&m).is_err());
    let mut m = good(); m.insert("more_image_2".into(), json!("")); m.insert("more_alt_2".into(), json!(""));
    assert!(parse_form(&m).is_ok()); // empty optional inputs are fine
}

fn tag(id: &str, name: &str, slug: &str) -> serde_json::Value {
    json!({"id": id, "isDraft": false, "fieldData": {"name": name, "slug": slug}})
}

#[test]
fn tags_and_categories() {
    let live = vec![tag("64f1a2b3c4d5e6f708192a01", "Stoneware", "stoneware"),
                    tag("64f1a2b3c4d5e6f708192a02", "Gifts, under 50", "gifts"),  // comma: not a valid Shopify tag
                    tag("64f1a2b3c4d5e6f708192a03", "Dishwasher safe", "dishwasher-safe")];
    let id = |s: &str| WebflowId::try_from(s.to_string()).unwrap();
    let t = resolve_tags(&[id("64f1a2b3c4d5e6f708192a01"), id("64f1a2b3c4d5e6f708192a03")], &live).unwrap();
    assert_eq!(t[1].field_data.name.as_str(), "Dishwasher safe");
    assert!(resolve_tags(&[id("64f1a2b3c4d5e6f708192a02")], &live).is_err()); // referenced bad tag refused
    assert!(resolve_tags(&[id("64f1a2b3c4d5e6f708192aff")], &live).is_err()); // not published
    let cats = vec![json!({"id":"64f1a2b3c4d5e6f708192a10","fieldData":{"name":"Mugs","slug":"mugs","shopify-collection":"mugs-and-cups"}}),
                    json!({"id":"64f1a2b3c4d5e6f708192a11","fieldData":{"name":"Plates","slug":"plates","shopify-collection":"Plates"}})];
    assert_eq!(category_by_slug("mugs", &cats).unwrap().field_data.shopify_collection.as_str(), "mugs-and-cups");
    assert!(category_by_slug("plates", &cats).is_err()); // handle with a capital
    assert!(category_by_slug("bowls", &cats).is_err());
    assert!(check_tag_name("a,b").is_err());
    assert!(check_shopify_handle("mugs-and-cups").is_ok());
}

#[test]
fn gtin_or_exemption_never_neither() {
    let mut m = good(); m.remove("gtin");
    assert!(parse_form(&m).unwrap_err().contains("gtin: required, or set gtin-exemption"));
    m.insert("gtin_exemption".into(), json!("made_to_order"));
    m.insert("mpn".into(), json!("M-2468"));
    assert_eq!(parse_form(&m).unwrap_err(), "brand: required with an mpn");
    m.insert("brand".into(), json!("McCreary"));
    let d = parse_form(&m).unwrap();
    let item = d.webflow_item(None);
    assert!(item["fieldData"].get("gtin").is_none());
    assert_eq!(item["fieldData"]["gtin-exemption"], "made_to_order");
    assert_eq!(item["fieldData"]["mpn"], "M-2468");
    let mut both = good(); both.insert("gtin_exemption".into(), json!("one_of_a_kind"));
    assert!(parse_form(&both).unwrap_err().contains("both set"));
    let mut bad = good(); bad.remove("gtin"); bad.insert("gtin_exemption".into(), json!("no_barcode"));
    assert!(parse_form(&bad).is_err());                     // only the two real reasons
}
