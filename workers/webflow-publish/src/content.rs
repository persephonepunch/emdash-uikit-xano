// Images with alt text, rich text, and the JSON-LD built from them.
// Same principle as fields.rs: each rule is checked when the JSON is parsed; rejected, never corrected.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const MAX_ALT: usize = 250;
pub const MAX_MORE_IMAGES: usize = 25; // Webflow's multi-image limit
pub const MAX_RICH_TEXT: usize = 20_000;
pub const MAX_PLAIN_DESCRIPTION: usize = 5_000;

/// Image URL: https only, a host, at most 2048 characters. The allowed hosts are checked
/// separately (check_image_hosts), because they come from the Worker's settings.
pub fn check_image_url(s: &str) -> Result<url::Url, String> {
    let err = || "image url: https with a host, at most 2048 characters".to_string();
    if s.len() > 2048 { return Err(err()); }
    let u = url::Url::parse(s).map_err(|_| err())?;
    if u.scheme() != "https" || u.host_str().is_none() || !u.username().is_empty() || u.password().is_some() { return Err(err()); }
    Ok(u)
}

/// Alt text: required, 1 to 250 characters, not only spaces, no control characters.
pub fn check_alt(s: &str) -> Result<(), String> {
    let n = s.chars().count();
    if n == 0 || n > MAX_ALT || s.trim().is_empty() || s.chars().any(|c| c.is_control()) {
        return Err(format!("alt: required, 1 to {MAX_ALT} characters, no control characters"));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct ImageRef { pub url: String, pub alt: String }

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawImage { #[allow(dead_code)] file_id: Option<String>, url: String, alt: Option<String> }

impl<'de> Deserialize<'de> for ImageRef {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = RawImage::deserialize(d)?;
        ImageRef::new(&raw.url, raw.alt.as_deref().unwrap_or("")).map_err(serde::de::Error::custom)
    }
}

impl ImageRef {
    pub fn new(url: &str, alt: &str) -> Result<Self, String> {
        check_image_url(url)?;
        check_alt(alt)?;
        Ok(ImageRef { url: url.to_string(), alt: alt.to_string() })
    }
    pub fn host(&self) -> String {
        url::Url::parse(&self.url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
    }
}

/// Every image host must be in the allowlist (lower case, exact match).
pub fn check_image_hosts<'a>(images: impl IntoIterator<Item = &'a ImageRef>, allowed: &[&str]) -> Result<(), String> {
    for img in images {
        let h = img.host();
        if !allowed.iter().any(|a| a.eq_ignore_ascii_case(&h)) {
            return Err(format!("image url: host {h} is not allowed"));
        }
    }
    Ok(())
}

pub fn check_more_images(v: &[ImageRef]) -> Result<(), String> {
    if v.len() > MAX_MORE_IMAGES { Err(format!("more_images: at most {MAX_MORE_IMAGES}")) } else { Ok(()) }
}

// ---- Rich text ---------------------------------------------------------------------------

const TAGS: &[&str] = &["p", "h2", "h3", "h4", "h5", "h6", "blockquote", "ul", "ol", "li", "strong", "em", "b", "i", "a", "br"];
const ATTRS: &[&str] = &["href", "target", "rel", "id"];

/// Rich text (Webflow RichText is HTML). Allowed: the tags above; attributes href, target, rel, id;
/// href must be https: or mailto:. No comments, scripts, styles, images, iframes or event handlers.
/// At most 20,000 characters.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RichText(String);
impl From<RichText> for String { fn from(v: RichText) -> String { v.0 } }
impl TryFrom<String> for RichText {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> { check_rich_text(&s).map(|_| RichText(s)) }
}

pub fn check_rich_text(s: &str) -> Result<(), String> {
    if s.chars().count() > MAX_RICH_TEXT { return Err(format!("description: at most {MAX_RICH_TEXT} characters")); }
    let mut rest = s;
    while let Some(start) = rest.find('<') {
        let after = &rest[start + 1..];
        let end = after.find('>').ok_or("description: unclosed tag")?;
        let tag = &after[..end];
        check_tag(tag)?;
        rest = &after[end + 1..];
    }
    Ok(())
}

fn check_tag(tag: &str) -> Result<(), String> {
    if tag.starts_with('!') || tag.starts_with('?') { return Err("description: comments and declarations are not allowed".into()); }
    let (closing, body) = match tag.strip_prefix('/') { Some(b) => (true, b), None => (false, tag) };
    let body = body.strip_suffix('/').unwrap_or(body).trim_end();
    let name_len = body.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(body.len());
    let name = body[..name_len].to_ascii_lowercase();
    if !TAGS.contains(&name.as_str()) { return Err(format!("description: tag <{name}> is not allowed")); }
    let mut attrs = body[name_len..].trim();
    if closing && !attrs.is_empty() { return Err("description: closing tag with attributes".into()); }
    while !attrs.is_empty() {
        let n = attrs.find(|c: char| c == '=' || c.is_whitespace()).unwrap_or(attrs.len());
        let aname = attrs[..n].to_ascii_lowercase();
        if !ATTRS.contains(&aname.as_str()) { return Err(format!("description: attribute {aname} is not allowed")); }
        if aname == "href" && name != "a" { return Err("description: href only on <a>".into()); }
        attrs = attrs[n..].trim_start();
        let mut value = "";
        if let Some(v) = attrs.strip_prefix('=') {
            let v = v.trim_start();
            let (val, remaining) = match v.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let close = v[1..].find(q).ok_or("description: unclosed attribute quote")?;
                    (&v[1..1 + close], &v[close + 2..])
                }
                _ => { let e = v.find(char::is_whitespace).unwrap_or(v.len()); (&v[..e], &v[e..]) }
            };
            value = val;
            attrs = remaining.trim_start();
        }
        if aname == "href" {
            let lv = value.trim().to_ascii_lowercase();
            if !(lv.starts_with("https://") || lv.starts_with("mailto:")) {
                return Err("description: links must be https: or mailto:".into());
            }
        }
    }
    Ok(())
}

impl RichText {
    pub fn as_str(&self) -> &str { &self.0 }
    /// Plain text for JSON-LD: tags removed, common entities decoded, spaces collapsed, at most 5,000 characters.
    pub fn to_plain(&self) -> String {
        let mut out = String::new();
        let mut in_tag = false;
        for c in self.0.chars() {
            match c { '<' => { in_tag = true; out.push(' ') } '>' => in_tag = false, _ if !in_tag => out.push(c), _ => {} }
        }
        let decoded = out.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">")
            .replace("&quot;", "\"").replace("&#39;", "'").replace("&#x27;", "'").replace("&amp;", "&");
        let collapsed = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
        collapsed.chars().take(MAX_PLAIN_DESCRIPTION).collect()
    }
}

/// Plain textarea text from a form, as rich text: HTML-escaped, blank lines become paragraphs,
/// single line breaks become <br>. The result still goes through check_rich_text.
pub fn rich_text_from_plain(s: &str) -> Result<RichText, String> {
    let esc = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let paras: Vec<String> = s.replace("\r\n", "\n").split("\n\n")
        .map(|p| p.trim()).filter(|p| !p.is_empty())
        .map(|p| format!("<p>{}</p>", p.lines().map(esc).collect::<Vec<_>>().join("<br>")))
        .collect();
    RichText::try_from(paras.join(""))
}

/// schema.org Product JSON-LD. Alt text stays on the page's <img alt>; JSON-LD takes the URLs.
pub fn product_jsonld(name: &str, gtin14: Option<&str>, mpn: Option<&str>, brand: Option<&str>, hero: &ImageRef, more: &[ImageRef], description: Option<&RichText>) -> Value {
    let mut images = vec![hero.url.clone()];
    images.extend(more.iter().map(|i| i.url.clone()));
    let mut v = json!({
        "@context": "https://schema.org",
        "@type": "Product",
        "name": name,
        "image": images,
    });
    // Only identifiers that exist: no gtin14 for an exempt item, never an empty one.
    if let Some(g) = gtin14 { v["gtin14"] = json!(g); }
    if let Some(m) = mpn { v["mpn"] = json!(m); }
    if let Some(b) = brand { v["brand"] = json!({"@type": "Brand", "name": b}); }
    if let Some(d) = description {
        let plain = d.to_plain();
        if !plain.is_empty() { v["description"] = json!(plain); }
    }
    v
}
