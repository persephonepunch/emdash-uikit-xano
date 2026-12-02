// Webflow webhook: x-webflow-signature = hex(HMAC-SHA256(secret, "{timestamp}:{body}")),
// x-webflow-timestamp in milliseconds; reject anything older than 5 minutes.
use hmac::{Hmac, Mac};
use serde::Deserialize;
use sha2::Sha256;
use crate::content::{check_more_images, ImageRef, RichText};
use crate::fields::{check_identity, empty_as_none, Brand, GtinExemption, Mpn, Name, Slug, Timestamp, WebflowId};
use crate::gtin::Gtin14;
use crate::joins::MAX_TAGS;

pub const MAX_AGE_MS: u64 = 300_000;

pub fn verify(secret: &str, timestamp: &str, body: &str, signature: &str, now_ms: u64) -> Result<(), &'static str> {
    let ts: u64 = timestamp.parse().map_err(|_| "bad timestamp")?;
    if now_ms.abs_diff(ts) > MAX_AGE_MS { return Err("stale timestamp"); }
    let sig = hex::decode(signature).map_err(|_| "bad signature")?;
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).map_err(|_| "bad key")?;
    mac.update(format!("{timestamp}:{body}").as_bytes());
    mac.verify_slice(&sig).map_err(|_| "signature mismatch") // constant-time compare
}

/// Each Webflow webhook created with a site token has its own secret, so the Worker keeps a
/// comma-separated list and accepts a signature from any of them.
pub fn verify_any(secrets: &str, timestamp: &str, body: &str, signature: &str, now_ms: u64) -> Result<(), &'static str> {
    let mut last = Err("no secret configured");
    for s in secrets.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        last = verify(s, timestamp, body, signature, now_ms);
        if last.is_ok() || last == Err("stale timestamp") { return last; }
    }
    last
}

/// Read only the trigger first; the payload shape depends on it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trigger { pub trigger_type: String }

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event { pub trigger_type: String, pub payload: ItemRef }

/// form_submission: payload.name is the form's name, payload.id the submission id,
/// payload.data the fields keyed by each input's Name in the Designer.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormEvent { pub trigger_type: String, pub payload: FormPayload }

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormPayload {
    pub name: String,
    pub id: String,
    pub data: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRef { pub id: WebflowId, pub collection_id: WebflowId }

// The typed shape of one Collection item. Unknown fields are refused, and a GTIN
// stored as a number fails here, not three systems later.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProductFields {
    pub name: Name,
    pub slug: Slug,
    /// A valid GTIN, or none with a gtin-exemption (never a blank on its own).
    #[serde(default, deserialize_with = "empty_as_none")]
    pub gtin: Option<Gtin14>,
    #[serde(rename = "gtin-exemption", default, deserialize_with = "gtin_exemption_opt")]
    pub gtin_exemption: Option<GtinExemption>,
    #[serde(default, deserialize_with = "empty_as_none")]
    pub mpn: Option<Mpn>,
    #[serde(default, deserialize_with = "empty_as_none")]
    pub brand: Option<Brand>,
    #[serde(rename = "hero-image")]
    pub hero_image: ImageRef,
    #[serde(rename = "more-images", default)]
    pub more_images: Option<Vec<ImageRef>>,
    #[serde(default)]
    pub description: Option<RichText>,
    #[serde(default)]
    pub category: Option<WebflowId>,
    #[serde(default)]
    pub tags: Option<Vec<WebflowId>>,
}

impl ProductFields {
    pub fn more(&self) -> &[ImageRef] { self.more_images.as_deref().unwrap_or(&[]) }
    pub fn tag_ids(&self) -> &[WebflowId] { self.tags.as_deref().unwrap_or(&[]) }
    /// Rules that span fields or lists, checked after parsing.
    pub fn check(&self) -> Result<(), String> {
        check_identity(self.gtin.is_some(), self.gtin_exemption, self.mpn.is_some(), self.brand.is_some())?;
        check_more_images(self.more())?;
        if self.tag_ids().len() > MAX_TAGS { return Err(format!("tags: at most {MAX_TAGS}")); }
        Ok(())
    }
}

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

fn gtin_exemption_opt<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<GtinExemption>, D::Error> {
    match Option::<String>::deserialize(d)? {
        None => Ok(None),
        Some(s) if s.is_empty() => Ok(None),
        Some(s) => GtinExemption::try_from(s).map(Some).map_err(serde::de::Error::custom),
    }
}
