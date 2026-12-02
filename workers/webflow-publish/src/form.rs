// The onboarding form (Gate 1 in the browser) arrives as a Webflow form_submission.
// Its values are checked with the same types as a Collection item, then become a DRAFT
// item in Webflow, so an editor reviews it before it is published (and only then reaches Xano).
use serde_json::{json, Map, Value};
use crate::content::{check_more_images, rich_text_from_plain, ImageRef, RichText};
use crate::fields::{check_identity, Brand, GtinExemption, Mpn, Name, Slug};
use crate::gtin::Gtin14;

pub const MORE_SLOTS: usize = 4;

/// The form's input names (the Name of each input in the Designer).
pub fn allowed_keys() -> Vec<String> {
    let mut k: Vec<String> = ["name", "slug", "gtin", "gtin_exemption", "mpn", "brand", "description", "hero_image", "hero_alt", "category"]
        .iter().map(|s| s.to_string()).collect();
    for i in 1..=MORE_SLOTS { k.push(format!("more_image_{i}")); k.push(format!("more_alt_{i}")); }
    k
}

#[derive(Debug)]
pub struct Draft {
    pub name: Name,
    pub slug: Slug,
    pub gtin: Option<Gtin14>,
    pub gtin_exemption: Option<GtinExemption>,
    pub mpn: Option<Mpn>,
    pub brand: Option<Brand>,
    pub hero: ImageRef,
    pub more: Vec<ImageRef>,
    pub description: Option<RichText>,
    /// The category's slug from a select input; the Worker looks up its item id.
    pub category_slug: Option<Slug>,
}

/// Text value of one input: must be a string (a number means the input wasn't Plain text and
/// leading zeros may already be gone). An empty string counts as not filled in.
fn text(data: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match data.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.is_empty() => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("{key}: must be text")),
    }
}

fn required(data: &Map<String, Value>, key: &str) -> Result<String, String> {
    text(data, key)?.ok_or_else(|| format!("{key}: required"))
}

pub fn parse_form(data: &Map<String, Value>) -> Result<Draft, String> {
    let allowed = allowed_keys();
    if let Some(k) = data.keys().find(|k| !allowed.contains(k)) {
        return Err(format!("form: unknown field {k}"));
    }
    let name = Name::try_from(required(data, "name")?)?;
    let slug = Slug::try_from(required(data, "slug")?)?;
    let gtin = match text(data, "gtin")? { Some(g) => Some(Gtin14::try_from(g)?), None => None };
    let gtin_exemption = match text(data, "gtin_exemption")? { Some(e) => Some(GtinExemption::try_from(e)?), None => None };
    let mpn = match text(data, "mpn")? { Some(m) => Some(Mpn::try_from(m)?), None => None };
    let brand = match text(data, "brand")? { Some(b) => Some(Brand::try_from(b)?), None => None };
    check_identity(gtin.is_some(), gtin_exemption, mpn.is_some(), brand.is_some())?;
    let hero = ImageRef::new(&required(data, "hero_image")?, &required(data, "hero_alt")?)
        .map_err(|e| format!("hero_image: {e}"))?;
    let mut more = Vec::new();
    for i in 1..=MORE_SLOTS {
        match (text(data, &format!("more_image_{i}"))?, text(data, &format!("more_alt_{i}"))?) {
            (None, None) => {}
            (Some(u), Some(a)) => more.push(ImageRef::new(&u, &a).map_err(|e| format!("more_image_{i}: {e}"))?),
            (Some(_), None) => return Err(format!("more_alt_{i}: required when more_image_{i} is set")),
            (None, Some(_)) => return Err(format!("more_image_{i}: required when more_alt_{i} is set")),
        }
    }
    check_more_images(&more)?;
    let description = match text(data, "description")? { Some(d) => Some(rich_text_from_plain(&d)?), None => None };
    let category_slug = match text(data, "category")? { Some(c) => Some(Slug::try_from(c).map_err(|e| format!("category: {e}"))?), None => None };
    Ok(Draft { name, slug, gtin, gtin_exemption, mpn, brand, hero, more, description, category_slug })
}

impl Draft {
    pub fn images(&self) -> impl Iterator<Item = &ImageRef> { std::iter::once(&self.hero).chain(self.more.iter()) }

    /// fieldData for POST /v2/collections/{products}/items (created as a draft).
    pub fn webflow_item(&self, category_id: Option<&str>) -> Value {
        let img = |i: &ImageRef| json!({ "url": i.url, "alt": i.alt });
        let mut fd = json!({
            "name": self.name.as_str(),
            "slug": self.slug.as_str(),
            "hero-image": img(&self.hero),
        });
        if let Some(g) = &self.gtin { fd["gtin"] = json!(g.as_str()); }
        if let Some(e) = &self.gtin_exemption { fd["gtin-exemption"] = json!(e.as_str()); }
        if let Some(m) = &self.mpn { fd["mpn"] = json!(m.as_str()); }
        if let Some(b) = &self.brand { fd["brand"] = json!(b.as_str()); }
        if !self.more.is_empty() { fd["more-images"] = json!(self.more.iter().map(img).collect::<Vec<_>>()); }
        if let Some(d) = &self.description { fd["description"] = json!(d.as_str()); }
        if let Some(c) = category_id { fd["category"] = json!(c); }
        json!({ "isArchived": false, "isDraft": true, "fieldData": fd })
    }
}
