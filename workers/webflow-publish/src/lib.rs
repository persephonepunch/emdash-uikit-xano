pub mod content;
pub mod fields;
pub mod form;
pub mod gtin;
pub mod joins;
pub mod webhook;

#[cfg(target_arch = "wasm32")]
mod worker_entry {
    use crate::content::{check_image_hosts, product_jsonld, ImageRef};
    use crate::form::parse_form;
    use crate::joins::{category_by_slug, resolve_tags, CategoryItem, Page};
    use crate::webhook::{status_for_xano, verify_any, Event, FormEvent, Item, Trigger};
    use serde_json::{json, Value};
    use worker::*;

    /// Why a step stopped: Refuse = the data breaks a rule (log it, 422); Retry = a service
    /// failed (502, so Webflow retries).
    enum Fail { Refuse(String), Retry(String) }
    type Step<T> = std::result::Result<T, Fail>;

    #[event(fetch)]
    async fn fetch(mut req: Request, env: Env, _ctx: Context) -> Result<Response> {
        if req.method() != Method::Post || req.path() != "/webflow" {
            return Response::error("not found", 404);
        }
        let h = req.headers();
        let ts = h.get("x-webflow-timestamp")?.unwrap_or_default();
        let sig = h.get("x-webflow-signature")?.unwrap_or_default();
        let body = req.text().await?; // the raw body, exactly as signed
        let secrets = env.secret("WEBFLOW_WEBHOOK_SECRETS")?.to_string();
        if verify_any(&secrets, &ts, &body, &sig, Date::now().as_millis()).is_err() {
            return Response::error("unauthorized", 401); // not logged: the caller isn't Webflow
        }
        let trigger: Trigger = match serde_json::from_str(&body) {
            Ok(t) => t,
            Err(e) => return Response::error(format!("invalid event: {e}"), 400),
        };
        match trigger.trigger_type.as_str() {
            "collection_item_published" => published(&env, &body).await,
            "collection_item_unpublished" | "collection_item_deleted" => {
                let e: Event = match serde_json::from_str(&body) {
                    Ok(e) => e,
                    Err(e) => return Response::error(format!("invalid event: {e}"), 400),
                };
                if e.payload.collection_id.as_str() != env.var("PRODUCTS_COLLECTION_ID")?.to_string() {
                    return Response::ok("ignored: another collection");
                }
                let id = e.payload.id.as_str();
                forward(&env, json!({"type": "unpublished", "webflow_id": id}), &format!("webflow:{id}:unpublished")).await
            }
            "form_submission" => onboarding_form(&env, &body).await,
            _ => Response::ok("ignored"),
        }
    }

    // ---- Webflow API -------------------------------------------------------------------

    async fn webflow(env: &Env, method: Method, path: &str, body: Option<&Value>) -> Step<(u16, String)> {
        let token = env.secret("WEBFLOW_TOKEN").map_err(|e| Fail::Retry(e.to_string()))?.to_string();
        let headers = Headers::new();
        let set = |k: &str, v: &str| headers.set(k, v).map_err(|e| Fail::Retry(e.to_string()));
        set("authorization", &format!("Bearer {token}"))?;
        set("accept", "application/json")?;
        let mut init = RequestInit::new();
        init.with_method(method).with_headers(headers.clone());
        if let Some(b) = body {
            set("content-type", "application/json")?;
            init.with_headers(headers).with_body(Some(b.to_string().into()));
        }
        let url = format!("https://api.webflow.com/v2{path}");
        let req = Request::new_with_init(&url, &init).map_err(|e| Fail::Retry(e.to_string()))?;
        let mut res = Fetch::Request(req).send().await.map_err(|e| Fail::Retry(format!("webflow unreachable: {e}")))?;
        let text = res.text().await.unwrap_or_default();
        Ok((res.status_code(), text))
    }

    /// Every live item of a Collection (100 per page, at most 10 pages).
    async fn list_live(env: &Env, collection: &str) -> Step<Vec<Value>> {
        let mut out = Vec::new();
        for page in 0..10u32 {
            let (st, text) = webflow(env, Method::Get, &format!("/collections/{collection}/items/live?limit=100&offset={}", page * 100), None).await?;
            if !(200..300).contains(&st) { return Err(Fail::Retry(format!("webflow api {st} listing {collection}"))); }
            let p: Page = serde_json::from_str(&text).map_err(|e| Fail::Retry(format!("webflow list: {e}")))?;
            let n = p.items.len() as u32;
            out.extend(p.items);
            if n == 0 || p.pagination.offset + n >= p.pagination.total { break; }
        }
        Ok(out)
    }

    fn image_hosts(env: &Env) -> Step<Vec<String>> {
        let v = env.var("IMAGE_HOSTS").map_err(|e| Fail::Retry(e.to_string()))?.to_string();
        Ok(v.split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect())
    }

    fn var(env: &Env, k: &str) -> Step<String> {
        env.var(k).map(|v| v.to_string()).map_err(|e| Fail::Retry(e.to_string()))
    }

    // ---- Published Collection item -----------------------------------------------------

    async fn published(env: &Env, body: &str) -> Result<Response> {
        let e: Event = match serde_json::from_str(body) {
            Ok(e) => e,
            Err(e) => return Response::error(format!("invalid event: {e}"), 400),
        };
        let id = e.payload.id.as_str().to_string();
        match published_body(env, &e).await {
            Ok(Some(b)) => forward(env, b, &format!("webflow:{id}:published")).await,
            Ok(None) => Response::ok("ignored: another collection"),
            Err(f) => finish(env, f, &id, &format!("webflow:{id}:refused")).await,
        }
    }

    async fn published_body(env: &Env, e: &Event) -> Step<Option<Value>> {
        let products = var(env, "PRODUCTS_COLLECTION_ID")?;
        if e.payload.collection_id.as_str() != products { return Ok(None); }
        let id = e.payload.id.as_str();
        // Read the live item from Webflow, not the webhook body: Webflow is the source.
        let (st, text) = webflow(env, Method::Get, &format!("/collections/{products}/items/{id}/live"), None).await?;
        if !(200..300).contains(&st) { return Err(Fail::Retry(format!("webflow api {st}"))); }
        let item: Item = serde_json::from_str(&text).map_err(|e| Fail::Refuse(format!("invalid item: {e}")))?;
        let f = &item.field_data;
        f.check().map_err(Fail::Refuse)?;
        let hosts = image_hosts(env)?;
        let hosts: Vec<&str> = hosts.iter().map(String::as_str).collect();
        check_image_hosts(std::iter::once(&f.hero_image).chain(f.more().iter()), &hosts).map_err(Fail::Refuse)?;

        let category: Option<CategoryItem> = match &f.category {
            None => None,
            Some(cid) => {
                let cats = var(env, "CATEGORIES_COLLECTION_ID")?;
                let (st, text) = webflow(env, Method::Get, &format!("/collections/{cats}/items/{}/live", cid.as_str()), None).await?;
                if st == 404 { return Err(Fail::Refuse(format!("category: {} is not published", cid.as_str()))); }
                if !(200..300).contains(&st) { return Err(Fail::Retry(format!("webflow api {st} reading category"))); }
                Some(serde_json::from_str(&text).map_err(|e| Fail::Refuse(format!("category {}: {e}", cid.as_str())))?)
            }
        };
        let tags = if f.tag_ids().is_empty() { vec![] } else {
            let live = list_live(env, &var(env, "TAGS_COLLECTION_ID")?).await?;
            resolve_tags(f.tag_ids(), &live).map_err(Fail::Refuse)?
        };

        let mut jsonld = product_jsonld(f.name.as_str(), f.gtin.as_str(), &f.hero_image, f.more(), f.description.as_ref());
        if let Some(c) = &category { jsonld["category"] = json!(c.field_data.name.as_str()); }
        let img = |i: &ImageRef| json!({"url": i.url, "alt": i.alt});
        Ok(Some(json!({
            "type": "published",
            "webflow_id": id,
            "name": f.name.as_str(),
            "slug": f.slug.as_str(),
            "gtin": f.gtin.as_str(),
            "last_published": item.last_published.as_ref().map(|t| t.as_str()),
            "hero_image": img(&f.hero_image),
            "more_images": f.more().iter().map(img).collect::<Vec<_>>(),
            "description_html": f.description.as_ref().map(|d| d.as_str()),
            "category": category.as_ref().map(|c| json!({
                "webflow_id": c.id.as_str(), "slug": c.field_data.slug.as_str(),
                "name": c.field_data.name.as_str(), "shopify_collection": c.field_data.shopify_collection.as_str()})),
            "tags": tags.iter().map(|t| json!({"webflow_id": t.id.as_str(), "slug": t.field_data.slug.as_str(), "name": t.field_data.name.as_str()})).collect::<Vec<_>>(),
            "shopify_collection": category.as_ref().map(|c| c.field_data.shopify_collection.as_str()),
            "shopify_tags": tags.iter().map(|t| t.field_data.name.as_str()).collect::<Vec<_>>(),
            "jsonld": jsonld,
        })))
    }

    // ---- Onboarding form ---------------------------------------------------------------

    async fn onboarding_form(env: &Env, body: &str) -> Result<Response> {
        let e: FormEvent = match serde_json::from_str(body) {
            Ok(e) => e,
            Err(e) => return Response::error(format!("invalid form event: {e}"), 400),
        };
        if e.payload.name != env.var("ONBOARDING_FORM_NAME")?.to_string() {
            return Response::ok("ignored: another form");
        }
        let sid = e.payload.id.clone();
        // One submission makes one draft, however often Webflow retries.
        let kv = env.kv("FORM_SEEN")?;
        let key = format!("form:{sid}");
        if kv.get(&key).text().await?.is_some() {
            return Response::ok("duplicate: already drafted");
        }
        match draft_from_form(env, &e).await {
            Ok((item_id, log)) => {
                kv.put(&key, &item_id)?.expiration_ttl(60 * 60 * 24 * 30).execute().await?;
                forward(env, log, &format!("webflow-form:{sid}:drafted")).await
            }
            Err(f) => finish_form(env, f, &sid).await,
        }
    }

    async fn draft_from_form(env: &Env, e: &FormEvent) -> Step<(String, Value)> {
        let draft = parse_form(&e.payload.data).map_err(Fail::Refuse)?;
        let hosts = image_hosts(env)?;
        let hosts: Vec<&str> = hosts.iter().map(String::as_str).collect();
        check_image_hosts(draft.images(), &hosts).map_err(Fail::Refuse)?;
        let category_id = match &draft.category_slug {
            None => None,
            Some(s) => {
                let live = list_live(env, &var(env, "CATEGORIES_COLLECTION_ID")?).await?;
                Some(category_by_slug(s.as_str(), &live).map_err(Fail::Refuse)?.id.as_str().to_string())
            }
        };
        let products = var(env, "PRODUCTS_COLLECTION_ID")?;
        let (st, text) = webflow(env, Method::Post, &format!("/collections/{products}/items"), Some(&draft.webflow_item(category_id.as_deref()))).await?;
        if matches!(st, 400 | 409 | 422) {
            let msg: String = text.chars().take(300).collect();
            return Err(Fail::Refuse(format!("webflow refused the draft ({st}): {msg}")));
        }
        if !(200..300).contains(&st) { return Err(Fail::Retry(format!("webflow api {st} creating draft"))); }
        let created: Value = serde_json::from_str(&text).map_err(|e| Fail::Retry(format!("webflow create: {e}")))?;
        let item_id = created.get("id").and_then(|v| v.as_str()).ok_or_else(|| Fail::Retry("webflow create: no id".into()))?.to_string();
        let log = json!({
            "type": "form_drafted", "webflow_id": item_id,
            "name": draft.name.as_str(), "slug": draft.slug.as_str(), "gtin": draft.gtin.as_str(),
            "reason": format!("submission {}", e.payload.id),
        });
        Ok((item_id, log))
    }

    // ---- Endings -----------------------------------------------------------------------

    async fn finish(env: &Env, f: Fail, id: &str, key: &str) -> Result<Response> {
        match f {
            Fail::Retry(m) => Response::error(m, 502),
            Fail::Refuse(reason) => {
                // Refused in Rust: log it in Xano (webflow_events) first, then tell Webflow.
                let _ = forward(env, json!({"type": "refused", "webflow_id": id, "reason": reason}), key).await;
                Response::error(reason, 422)
            }
        }
    }

    async fn finish_form(env: &Env, f: Fail, sid: &str) -> Result<Response> {
        match f {
            Fail::Retry(m) => Response::error(m, 502),
            Fail::Refuse(reason) => {
                let _ = forward(env, json!({"type": "form_refused", "webflow_id": sid, "reason": reason}),
                                &format!("webflow-form:{sid}:refused")).await;
                Response::error(reason, 422)
            }
        }
    }

    // Hand the checked item to Xano; it validates again, stores it and logs the call
    // in webflow_events. Xano's answer decides what Webflow sees.
    async fn forward(env: &Env, body: Value, idempotency_key: &str) -> Result<Response> {
        let headers = Headers::new();
        headers.set("content-type", "application/json")?;
        headers.set("idempotency-key", idempotency_key)?;
        headers.set("authorization", &format!("Bearer {}", env.secret("XANO_API_KEY")?))?;
        let url = env.var("XANO_ITEMS_URL")?.to_string();
        let kind = body.get("type").and_then(|t| t.as_str()).unwrap_or("").to_string();
        let mut res = match Fetch::Request(Request::new_with_init(&url, RequestInit::new()
            .with_method(Method::Post).with_headers(headers).with_body(Some(body.to_string().into())))?).send().await {
            Ok(r) => r,
            Err(e) => return Response::error(format!("xano unreachable: {e}"), 502),
        };
        let xano = res.status_code();
        let text = res.text().await.unwrap_or_default();
        match status_for_xano(xano) {
            200 => Response::ok(format!("{kind}: stored")),
            code => Response::error(format!("{kind}: xano {xano}: {text}"), code),
        }
    }
}
