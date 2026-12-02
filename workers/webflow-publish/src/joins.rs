// Category and tag joins. In Webflow they are Reference / Multi-reference fields pointing at
// a Categories and a Tags Collection. The Worker reads the referenced items and sends Xano the
// keys Shopify joins on: the category's Shopify collection handle and the tag names.
use serde::{Deserialize, Serialize};
use crate::fields::{check_slug, Name, Slug, WebflowId};

pub const MAX_TAGS: usize = 25;

/// Shopify handle: lowercase letters, digits and single hyphens, 1 to 255 characters.
pub fn check_shopify_handle(s: &str) -> Result<(), String> {
    if s.len() <= 255 && check_slug(s).is_ok() { Ok(()) }
    else { Err("shopify-collection: a Shopify handle (lowercase letters, digits, single hyphens), 1 to 255 characters".into()) }
}

/// Shopify tag: 1 to 255 characters, no commas (Shopify splits tags on commas), no control characters.
pub fn check_tag_name(s: &str) -> Result<(), String> {
    let n = s.chars().count();
    if n == 0 || n > 255 || s.trim().is_empty() || s.contains(',') || s.chars().any(|c| c.is_control()) {
        return Err("tag name: 1 to 255 characters, no commas".into());
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ShopifyHandle(String);
impl TryFrom<String> for ShopifyHandle { type Error = String; fn try_from(s: String) -> Result<Self, String> { check_shopify_handle(&s).map(|_| ShopifyHandle(s)) } }
impl From<ShopifyHandle> for String { fn from(v: ShopifyHandle) -> String { v.0 } }
impl ShopifyHandle { pub fn as_str(&self) -> &str { &self.0 } }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TagName(String);
impl TryFrom<String> for TagName { type Error = String; fn try_from(s: String) -> Result<Self, String> { check_tag_name(&s).map(|_| TagName(s)) } }
impl From<TagName> for String { fn from(v: TagName) -> String { v.0 } }
impl TagName { pub fn as_str(&self) -> &str { &self.0 } }

/// One item of the Categories Collection.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CategoryFields {
    pub name: Name,
    pub slug: Slug,
    #[serde(rename = "shopify-collection")]
    pub shopify_collection: ShopifyHandle,
}

/// One item of the Tags Collection. The tag name is what Shopify stores as a product tag.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TagFields { pub name: TagName, pub slug: Slug }

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryItem { pub id: WebflowId, pub field_data: CategoryFields }

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagItem { pub id: WebflowId, pub field_data: TagFields }

/// A page of live items from GET /v2/collections/{id}/items/live. Items stay as JSON until
/// one is referenced, so an unrelated bad item in the Tags Collection can't block a publish.
#[derive(Debug, Deserialize)]
pub struct Page { pub items: Vec<serde_json::Value>, pub pagination: Pagination }

#[derive(Debug, Deserialize)]
pub struct Pagination { pub limit: u32, pub offset: u32, pub total: u32 }

fn id_of(v: &serde_json::Value) -> Option<&str> { v.get("id").and_then(|i| i.as_str()) }

/// The referenced tags, from the live Tags Collection. Every reference must resolve to a
/// published tag that passes its rules; one that doesn't is refused rather than dropped.
pub fn resolve_tags(ids: &[WebflowId], live: &[serde_json::Value]) -> Result<Vec<TagItem>, String> {
    if ids.len() > MAX_TAGS { return Err(format!("tags: at most {MAX_TAGS}")); }
    ids.iter().map(|id| {
        let v = live.iter().find(|v| id_of(v) == Some(id.as_str()))
            .ok_or_else(|| format!("tags: {} is not a published tag", id.as_str()))?;
        serde_json::from_value::<TagItem>(v.clone()).map_err(|e| format!("tag {}: {e}", id.as_str()))
    }).collect()
}

/// The published category whose slug matches (for the onboarding form's select input).
pub fn category_by_slug(slug: &str, live: &[serde_json::Value]) -> Result<CategoryItem, String> {
    let v = live.iter().find(|v| v.pointer("/fieldData/slug").and_then(|s| s.as_str()) == Some(slug))
        .ok_or_else(|| format!("category: no published category with slug {slug}"))?;
    serde_json::from_value::<CategoryItem>(v.clone()).map_err(|e| format!("category {slug}: {e}"))
}
