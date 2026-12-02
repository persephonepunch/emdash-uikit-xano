// Webflow webhook: x-webflow-signature = hex(HMAC-SHA256(secret, "{timestamp}:{body}")),
// x-webflow-timestamp in milliseconds; reject anything older than 5 minutes.
use hmac::{Hmac, Mac};
use serde::Deserialize;
use sha2::Sha256;
use crate::fields::{Name, Slug, Timestamp, WebflowId};
use crate::gtin::Gtin14;

pub const MAX_AGE_MS: u64 = 300_000;

pub fn verify(secret: &str, timestamp: &str, body: &str, signature: &str, now_ms: u64) -> Result<(), &'static str> {
    let ts: u64 = timestamp.parse().map_err(|_| "bad timestamp")?;
    if now_ms.abs_diff(ts) > MAX_AGE_MS { return Err("stale timestamp"); }
    let sig = hex::decode(signature).map_err(|_| "bad signature")?;
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).map_err(|_| "bad key")?;
    mac.update(format!("{timestamp}:{body}").as_bytes());
    mac.verify_slice(&sig).map_err(|_| "signature mismatch") // constant-time compare
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event { pub trigger_type: String, pub payload: ItemRef }

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRef { pub id: WebflowId, pub collection_id: WebflowId }

// The typed shape of one Collection item. Unknown fields are refused, and a GTIN
// stored as a number fails here, not three systems later.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProductFields { pub name: Name, pub slug: Slug, pub gtin: Gtin14 }

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item { pub id: WebflowId, pub last_published: Option<Timestamp>, pub field_data: ProductFields }

/// What the Worker tells Webflow after Xano answers. Webflow retries any non-2xx,
/// so a failure is never reported as success.
/// - 2xx: stored (or logged) in Xano -> 200
/// - 400: Xano refused the item (already logged in webflow_events) -> 422
/// - anything else (403 wrong token, 5xx, rate limit) -> 502, so Webflow retries
pub fn status_for_xano(xano_status: u16) -> u16 {
    match xano_status {
        200..=299 => 200,
        400 => 422,
        _ => 502,
    }
}
