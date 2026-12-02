use webflow_publish::breaker::*;

#[test]
fn trips_on_share_not_count() {
    let b = Breaker::default(); // more than 20%, at least 5 items
    assert!(!b.trips(1, 5));   // 20%: not more than 20%
    assert!(b.trips(2, 5));    // 40%
    assert!(!b.trips(5, 25));  // 20%
    assert!(b.trips(6, 25));   // 24%
    assert!(!b.trips(3, 4));   // 75%, but too few items to be a pattern
    assert!(!b.trips(0, 0));
    assert!(b.trips(25, 25));  // the whole run failed: a systemic fault
}

#[test]
fn settings_fall_back_to_safe_defaults() {
    assert_eq!(Breaker::from_settings(Some("0.1"), Some("10")), Breaker { max_failure_share: 0.1, min_batch: 10 });
    assert_eq!(Breaker::from_settings(None, None), Breaker::default());
    assert_eq!(Breaker::from_settings(Some("1.5"), Some("0")), Breaker::default()); // out of range
    assert_eq!(Breaker::from_settings(Some("twenty"), Some("-1")), Breaker::default());
}

#[test]
fn reasons_are_sampled_and_distinct() {
    let r: Vec<String> = ["no Shopify variant has barcode 1", "shopify 401: token refused", "shopify 401: token refused",
        "a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
    let s = sample_reasons(&r, 5);
    assert_eq!(s.len(), 5);
    assert_eq!(s.iter().filter(|x| x.contains("401")).count(), 1);
    assert!(sample_reasons(&["x".repeat(500)], 5)[0].len() <= 200);
}
