use hmac::{Hmac, Mac};
use sha2::Sha256;
use webflow_publish::{gtin::Gtin14, webhook::*};

#[test]
fn gtin_round_trip() {
    assert_eq!(Gtin14::try_from("00012345678905".to_string()).unwrap().as_str(), "00012345678905");
    assert_eq!(Gtin14::try_from("012345678905".to_string()).unwrap().as_str(), "00012345678905");
    assert!(Gtin14::try_from("12345678905".to_string()).is_err());    // zeros stripped: 11 digits
    assert!(Gtin14::try_from("00012345678904".to_string()).is_err()); // wrong check digit
    assert!(Gtin14::try_from("09506000134352".to_string()).is_ok());
}

#[test]
fn gtin_as_number_is_refused() {
    let r: Result<ProductFields, _> = serde_json::from_str(r#"{"name":"a","slug":"a","gtin":12345678905}"#);
    assert!(r.is_err());
    let r: Result<ProductFields, _> = serde_json::from_str(r#"{"name":"a","slug":"a","gtin":"00012345678905","extra":1}"#);
    assert!(r.is_err());
}

fn sign(secret: &str, ts: &str, body: &str) -> String {
    let mut m = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    m.update(format!("{ts}:{body}").as_bytes());
    hex::encode(m.finalize().into_bytes())
}

#[test]
fn signature() {
    let body = r#"{"triggerType":"collection_item_published","payload":{"id":"i1","collectionId":"c1"}}"#;
    let ts = "1764590000000";
    let sig = sign("s3cret", ts, body);
    assert!(verify("s3cret", ts, body, &sig, 1764590060000).is_ok());
    assert_eq!(verify("wrong", ts, body, &sig, 1764590060000), Err("signature mismatch"));
    assert_eq!(verify("s3cret", ts, &body.replace("i1", "i2"), &sig, 1764590060000), Err("signature mismatch"));
    assert_eq!(verify("s3cret", ts, body, &sig, 1764590400001), Err("stale timestamp"));
    let e: Event = serde_json::from_str(body).unwrap();
    assert_eq!(e.payload.collection_id, "c1");
}

#[test]
fn xano_status_reaches_webflow() {
    assert_eq!(status_for_xano(200), 200); // stored or logged
    assert_eq!(status_for_xano(400), 422); // refused by Xano, already logged
    assert_eq!(status_for_xano(403), 502); // wrong token: retry after fixing the secret
    assert_eq!(status_for_xano(429), 502);
    assert_eq!(status_for_xano(500), 502);
}
