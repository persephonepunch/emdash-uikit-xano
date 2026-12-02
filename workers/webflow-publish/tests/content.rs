use webflow_publish::content::*;

#[test]
fn image_url_and_alt() {
    assert!(ImageRef::new("https://cdn.prod.website-files.com/x/mug.jpg", "Blue mug").is_ok());
    assert!(ImageRef::new("http://cdn.prod.website-files.com/x/mug.jpg", "Blue mug").is_err()); // not https
    assert!(ImageRef::new("javascript:alert(1)", "x").is_err());
    assert!(ImageRef::new("https://user:pw@h.example/a.jpg", "x").is_err());
    assert!(ImageRef::new("https://h.example/a.jpg", "").is_err());   // alt required
    assert!(ImageRef::new("https://h.example/a.jpg", "   ").is_err());
    assert!(ImageRef::new("https://h.example/a.jpg", &"a".repeat(251)).is_err());
    assert!(ImageRef::new("https://h.example/a.jpg", &"a".repeat(250)).is_ok());
    let r: Result<ImageRef, _> = serde_json::from_str(r#"{"fileId":"x","url":"https://h.example/a.jpg","alt":null}"#);
    assert!(r.is_err()); // Webflow image with no alt text
}

#[test]
fn image_hosts() {
    let a = ImageRef::new("https://cdn.prod.website-files.com/a.jpg", "a").unwrap();
    let b = ImageRef::new("https://evil.example/b.jpg", "b").unwrap();
    let allowed = ["cdn.prod.website-files.com"];
    assert!(check_image_hosts([&a], &allowed).is_ok());
    assert!(check_image_hosts([&a, &b], &allowed).is_err());
}

#[test]
fn rich_text_allowlist() {
    for ok in ["<p>Hand-thrown <strong>stoneware</strong>.</p>", "<h2 id=\"care\">Care</h2><ul><li>Dishwasher safe</li></ul>",
               "<p><a href=\"https://example.com/care\" target=\"_blank\" rel=\"noopener\">Care guide</a><br/></p>", "Plain text, no tags"] {
        assert!(check_rich_text(ok).is_ok(), "{ok}");
    }
    for bad in ["<script>alert(1)</script>", "<p onclick=\"x()\">a</p>", "<a href=\"javascript:alert(1)\">x</a>",
                "<img src=\"https://h/a.jpg\">", "<iframe src=\"https://h\"></iframe>", "<!-- note -->", "<p style=\"color:red\">a</p>",
                "<p class", "<a href=\"http://insecure\">x</a>", "<p href=\"https://x\">a</p>"] {
        assert!(check_rich_text(bad).is_err(), "{bad}");
    }
    assert!(check_rich_text(&"a".repeat(20_001)).is_err());
}

#[test]
fn plain_text_and_jsonld() {
    let d = RichText::try_from("<p>Hand-thrown &amp; glazed.</p><ul><li>12&nbsp;oz</li></ul>".to_string()).unwrap();
    assert_eq!(d.to_plain(), "Hand-thrown & glazed. 12 oz");
    let hero = ImageRef::new("https://cdn.prod.website-files.com/a.jpg", "Blue mug").unwrap();
    let more = vec![ImageRef::new("https://cdn.prod.website-files.com/b.jpg", "Mug from above").unwrap()];
    let j = product_jsonld("Blue mug", Some("00012345678905"), None, None, &hero, &more, Some(&d));
    assert_eq!(j["@type"], "Product");
    assert_eq!(j["gtin14"], "00012345678905");
    assert_eq!(j["image"][1], "https://cdn.prod.website-files.com/b.jpg");
    assert_eq!(j["description"], "Hand-thrown & glazed. 12 oz");
}

#[test]
fn textarea_becomes_safe_rich_text() {
    let r = rich_text_from_plain("Line one\nline two\n\n<script>x</script> & more").unwrap();
    assert_eq!(r.as_str(), "<p>Line one<br>line two</p><p>&lt;script&gt;x&lt;/script&gt; &amp; more</p>");
}

#[test]
fn jsonld_for_an_exempt_item() {
    let hero = ImageRef::new("https://cdn.prod.website-files.com/a.jpg", "Sofa").unwrap();
    let j = product_jsonld("Lounge sofa", None, Some("M-2468"), Some("McCreary"), &hero, &[], None);
    assert!(j.get("gtin14").is_none());                     // never an empty gtin14
    assert_eq!(j["mpn"], "M-2468");
    assert_eq!(j["brand"]["@type"], "Brand");
    assert_eq!(j["brand"]["name"], "McCreary");
}
