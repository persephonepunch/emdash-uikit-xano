pub mod audit;
pub mod breaker;
pub mod content;
pub mod fields;
pub mod form;
pub mod gtin;
pub mod joins;
pub mod shopify;
pub mod vendors;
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
        if (req.method() == Method::Get && req.path() == "/breaker") || (req.method() == Method::Post && req.path() == "/breaker/reset") {
            return breaker_route(&req, &env).await;
        }
        if req.method() == Method::Post && req.path() == "/audit" {
            return audit_on_demand(&req, &env).await;
        }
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

        let mut jsonld = product_jsonld(f.name.as_str(), f.gtin.as_ref().map(|g| g.as_str()), f.mpn.as_ref().map(|m| m.as_str()),
            f.brand.as_ref().map(|b| b.as_str()), &f.hero_image, f.more(), f.description.as_ref());
        if let Some(c) = &category { jsonld["category"] = json!(c.field_data.name.as_str()); }
        let img = |i: &ImageRef| json!({"url": i.url, "alt": i.alt});
        Ok(Some(json!({
            "type": "published",
            "webflow_id": id,
            "name": f.name.as_str(),
            "slug": f.slug.as_str(),
            "gtin": f.gtin.as_ref().map(|g| g.as_str()),
            "gtin_exemption": f.gtin_exemption.map(|e| e.as_str()),
            "mpn": f.mpn.as_ref().map(|m| m.as_str()),
            "brand": f.brand.as_ref().map(|b| b.as_str()),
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
            "name": draft.name.as_str(), "slug": draft.slug.as_str(), "gtin": draft.gtin.as_ref().map(|g| g.as_str()),
            "gtin_exemption": draft.gtin_exemption.map(|e| e.as_str()), "mpn": draft.mpn.as_ref().map(|m| m.as_str()), "brand": draft.brand.as_ref().map(|b| b.as_str()),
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

    // ---- Shopify: client-credentials token, GraphQL --------------------------------------

    fn xano_url(env: &Env, path: &str) -> Step<String> {
        let items = var(env, "XANO_ITEMS_URL")?;
        Ok(format!("{}/{path}", items.trim_end_matches("/webflow_items")))
    }

    async fn xano_post(env: &Env, path: &str, body: &Value) -> Step<Value> {
        let headers = Headers::new();
        let set = |k: &str, v: &str| headers.set(k, v).map_err(|e| Fail::Retry(e.to_string()));
        set("content-type", "application/json")?;
        set("authorization", &format!("Bearer {}", env.secret("XANO_API_KEY").map_err(|e| Fail::Retry(e.to_string()))?))?;
        let req = Request::new_with_init(&xano_url(env, path)?, RequestInit::new().with_method(Method::Post)
            .with_headers(headers).with_body(Some(body.to_string().into()))).map_err(|e| Fail::Retry(e.to_string()))?;
        let mut res = Fetch::Request(req).send().await.map_err(|e| Fail::Retry(format!("xano unreachable: {e}")))?;
        let st = res.status_code();
        let text = res.text().await.unwrap_or_default();
        if !(200..300).contains(&st) { return Err(Fail::Retry(format!("xano {path} {st}: {}", text.chars().take(200).collect::<String>()))); }
        serde_json::from_str(&text).map_err(|e| Fail::Retry(format!("xano {path}: {e}")))
    }

    /// A client-credentials access token (24 hours for a store in your organization),
    /// cached in KV until five minutes before it expires. No permanent Admin token.
    async fn shopify_token(env: &Env) -> Step<String> {
        let kv = env.kv("SHOPIFY_CACHE").map_err(|e| Fail::Retry(e.to_string()))?;
        if let Ok(Some(t)) = kv.get("shopify:token").text().await { return Ok(t); }
        let shop = var(env, "SHOPIFY_SHOP")?;
        let id = env.secret("SHOPIFY_CLIENT_ID").map_err(|e| Fail::Retry(e.to_string()))?.to_string();
        let secret = env.secret("SHOPIFY_CLIENT_SECRET").map_err(|e| Fail::Retry(e.to_string()))?.to_string();
        let form = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("grant_type", "client_credentials").append_pair("client_id", &id).append_pair("client_secret", &secret).finish();
        let headers = Headers::new();
        headers.set("content-type", "application/x-www-form-urlencoded").map_err(|e| Fail::Retry(e.to_string()))?;
        let req = Request::new_with_init(&format!("https://{shop}/admin/oauth/access_token"),
            RequestInit::new().with_method(Method::Post).with_headers(headers).with_body(Some(form.into())))
            .map_err(|e| Fail::Retry(e.to_string()))?;
        let mut res = Fetch::Request(req).send().await.map_err(|e| Fail::Retry(format!("shopify token: {e}")))?;
        let st = res.status_code();
        let text = res.text().await.unwrap_or_default();
        if !(200..300).contains(&st) { return Err(Fail::Retry(format!("shopify token {st}"))); }
        let v: Value = serde_json::from_str(&text).map_err(|e| Fail::Retry(format!("shopify token: {e}")))?;
        let token = v.get("access_token").and_then(|t| t.as_str()).ok_or_else(|| Fail::Retry("shopify token: no access_token".into()))?.to_string();
        let ttl = v.get("expires_in").and_then(|e| e.as_u64()).unwrap_or(3600).saturating_sub(300).max(60);
        if let Ok(put) = kv.put("shopify:token", &token) { let _ = put.expiration_ttl(ttl).execute().await; }
        Ok(token)
    }

    async fn shopify(env: &Env, token: &str, query: &str, variables: Value) -> Step<Value> {
        let shop = var(env, "SHOPIFY_SHOP")?;
        let headers = Headers::new();
        let set = |k: &str, v: &str| headers.set(k, v).map_err(|e| Fail::Retry(e.to_string()));
        set("content-type", "application/json")?;
        set("x-shopify-access-token", token)?;
        let body = json!({"query": query, "variables": variables}).to_string();
        let req = Request::new_with_init(&format!("https://{shop}/admin/api/{}/graphql.json", crate::shopify::API_VERSION),
            RequestInit::new().with_method(Method::Post).with_headers(headers).with_body(Some(body.into())))
            .map_err(|e| Fail::Retry(e.to_string()))?;
        let mut res = Fetch::Request(req).send().await.map_err(|e| Fail::Retry(format!("shopify unreachable: {e}")))?;
        let st = res.status_code();
        let text = res.text().await.unwrap_or_default();
        if st == 401 {
            if let Ok(kv) = env.kv("SHOPIFY_CACHE") { let _ = kv.delete("shopify:token").await; }
            return Err(Fail::Retry("shopify 401: token refused".into()));
        }
        if !(200..300).contains(&st) { return Err(Fail::Retry(format!("shopify {st}"))); }
        let v: Value = serde_json::from_str(&text).map_err(|e| Fail::Retry(format!("shopify: {e}")))?;
        if let Some(errs) = v.get("errors") { return Err(Fail::Retry(format!("shopify errors: {}", errs.to_string().chars().take(300).collect::<String>()))); }
        Ok(v.get("data").cloned().unwrap_or(Value::Null))
    }

    fn user_errors(data: &Value, op: &str) -> Step<()> {
        let errs = data.pointer(&format!("/{op}/userErrors")).and_then(|e| e.as_array()).cloned().unwrap_or_default();
        if errs.is_empty() { Ok(()) } else { Err(Fail::Refuse(format!("{op}: {}", Value::Array(errs)))) }
    }

    // ---- Sync: apply the join keys -------------------------------------------------------

    struct SyncResult { outcome: &'static str, product_id: Option<String>, applied_collection: Option<String>, applied_tags: Vec<String>, detail: String }

    fn strings(v: Option<&Value>) -> Vec<String> {
        v.and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_default()
    }

    /// Everything read and decided for one item, before anything is written.
    struct Prepared {
        pid: String,
        plan: crate::shopify::Plan,
        desired_info: Value,
        prev_tags: Vec<String>,
        prev_coll: Option<String>,
    }

    enum Prep { Ready(Prepared), Done(SyncResult) }

    impl Prep {
        fn failed(&self) -> bool { matches!(self, Prep::Done(r) if r.outcome != "synced") }
    }

    /// Read-only: find the product, read what's there, and plan. No writes to Shopify.
    async fn prepare_one(env: &Env, token: &str, row: &Value) -> Prep {
        use crate::joins::{ShopifyHandle, TagName};
        use crate::shopify::*;
        let prev_tags = strings(row.get("shopify_applied_tags"));
        let prev_coll = row.get("shopify_applied_collection").and_then(|c| c.as_str()).filter(|c| !c.is_empty()).map(str::to_string);
        let fail = |outcome: &'static str, detail: String, pid: Option<String>, coll: Option<String>, tags: Vec<String>|
            Prep::Done(SyncResult { outcome, product_id: pid, applied_collection: coll, applied_tags: tags, detail });
        let published = row.get("status").and_then(|s| s.as_str()) == Some("published");

        // Re-check the join keys read back from Xano with the same types.
        let desired_tags: Vec<String> = match strings(row.get("shopify_tags")).into_iter().map(TagName::try_from).collect::<std::result::Result<Vec<_>, _>>() {
            Ok(t) => t.into_iter().map(String::from).collect(),
            Err(e) => return fail("error", e, None, prev_coll, prev_tags),
        };
        let desired_coll = match row.get("shopify_collection").and_then(|c| c.as_str()).filter(|c| !c.is_empty()) {
            Some(h) => match ShopifyHandle::try_from(h.to_string()) { Ok(h) => Some(String::from(h)), Err(e) => return fail("error", e, None, prev_coll, prev_tags) },
            None => None,
        };

        // 1. The product, by the GTIN barcode join (or the one found before, when unpublishing).
        let known = row.get("shopify_product_id").and_then(|p| p.as_str()).filter(|p| !p.is_empty()).map(str::to_string);
        let pid = if published {
            let gtin = match row.get("gtin").and_then(|g| g.as_str()).map(|g| crate::gtin::Gtin14::try_from(g.to_string())) {
                Some(Ok(g)) => String::from(g),
                _ => return fail("error", "gtin: not a valid GTIN-14".into(), known, prev_coll, prev_tags),
            };
            let data = match shopify(env, token, FIND_BY_BARCODE, json!({"q": barcode_search(&gtin)})).await {
                Ok(d) => d, Err(Fail::Retry(m)) | Err(Fail::Refuse(m)) => return fail("error", m, known, prev_coll, prev_tags),
            };
            match match_product(data.pointer("/productVariants/nodes").unwrap_or(&Value::Null), &gtin) {
                Ok(Some(p)) => p,
                Ok(None) => return fail("not_found", format!("no Shopify variant has barcode {gtin} (searched {})", barcode_candidates(&gtin).join(", ")), known, prev_coll, prev_tags),
                Err(e) => return fail("error", e, known, prev_coll, prev_tags),
            }
        } else {
            match known { Some(p) => p, None => return fail("synced", "unpublished; nothing was applied in Shopify".into(), None, None, vec![]) }
        };

        // 2. What is there now.
        let current_tags = match shopify(env, token, PRODUCT_TAGS, json!({"id": pid})).await {
            Ok(d) if d.get("product").map(|p| !p.is_null()).unwrap_or(false) => strings(d.pointer("/product/tags")),
            Ok(_) => return fail("not_found", format!("{pid} no longer exists in Shopify"), None, prev_coll, prev_tags),
            Err(Fail::Retry(m)) | Err(Fail::Refuse(m)) => return fail("error", m, Some(pid), prev_coll, prev_tags),
        };
        let want_coll = if published { desired_coll.clone() } else { None };
        let mut desired_info = Value::Null;
        if let Some(h) = &want_coll {
            match shopify(env, token, COLLECTION, json!({"h": h, "p": pid})).await {
                Ok(d) => desired_info = d.get("collectionByIdentifier").cloned().unwrap_or(Value::Null),
                Err(Fail::Retry(m)) | Err(Fail::Refuse(m)) => return fail("error", m, Some(pid), prev_coll, prev_tags),
            }
            if desired_info.is_null() { return fail("error", format!("no Shopify collection with handle {h}"), Some(pid), prev_coll, prev_tags); }
            if conditions_source(&desired_info).is_none() && desired_info.get("hasProduct").and_then(|b| b.as_bool()) != Some(true) {
                return fail("error", format!("collection {h} has no conditions source to add the product to"), Some(pid), prev_coll, prev_tags);
            }
        }
        let in_desired = desired_info.get("hasProduct").and_then(|b| b.as_bool()).unwrap_or(false);

        // 3. Plan only.
        let plan = plan(&Want { published, tags: &desired_tags, collection: want_coll.as_deref() },
                        &Have { current_tags: &current_tags, in_desired_collection: in_desired, prev_applied_tags: &prev_tags, prev_applied_collection: prev_coll.as_deref() });
        Prep::Ready(Prepared { pid, plan, desired_info, prev_tags, prev_coll })
    }

    /// Writes: apply one plan step by step, keeping track of what the sync owns.
    async fn apply_one(env: &Env, token: &str, p: Prepared) -> SyncResult {
        use crate::shopify::*;
        let Prepared { pid, plan: p, desired_info, prev_tags, prev_coll } = p;
        let fail = |detail: String, pid: &str, coll: Option<String>, tags: Vec<String>|
            SyncResult { outcome: "error", product_id: Some(pid.to_string()), applied_collection: coll, applied_tags: tags, detail };
        let mut owned_tags = prev_tags.clone();
        let mut owned_coll = prev_coll.clone();
        let mut done: Vec<String> = Vec::new();
        let step = |r: Step<Value>, op: &str| -> std::result::Result<(), String> {
            match r { Ok(d) => user_errors(&d, op).map_err(|e| match e { Fail::Refuse(m) | Fail::Retry(m) => m }), Err(Fail::Retry(m)) | Err(Fail::Refuse(m)) => Err(m) }
        };
        if !p.tags_add.is_empty() {
            if let Err(m) = step(shopify(env, token, TAGS_ADD, json!({"id": pid, "tags": p.tags_add})).await, "tagsAdd") { return fail(m, &pid, owned_coll, owned_tags); }
            owned_tags.extend(p.tags_add.iter().cloned());
            done.push(format!("added tags {}", p.tags_add.join(" | ")));
        }
        if !p.tags_remove.is_empty() {
            if let Err(m) = step(shopify(env, token, TAGS_REMOVE, json!({"id": pid, "tags": p.tags_remove})).await, "tagsRemove") { return fail(m, &pid, owned_coll, owned_tags); }
            done.push(format!("removed tags {}", p.tags_remove.join(" | ")));
        }
        owned_tags = p.applied_tags.clone();
        if let Some(old) = &p.remove_from {
            match shopify(env, token, COLLECTION, json!({"h": old, "p": pid})).await {
                Ok(d) => {
                    let c = d.get("collectionByIdentifier").cloned().unwrap_or(Value::Null);
                    if c.get("hasProduct").and_then(|b| b.as_bool()) == Some(true) {
                        let (cid, src) = (c.get("id").and_then(|i| i.as_str()).unwrap_or(""), conditions_source(&c));
                        let Some(src) = src else { return fail(format!("collection {old} has no conditions source"), &pid, owned_coll, owned_tags) };
                        if let Err(m) = step(shopify(env, token, COLLECTION_UPDATE, json!({"c": selection_input(cid, &src, &pid, false)})).await, "collectionUpdate") {
                            return fail(m, &pid, owned_coll, owned_tags);
                        }
                    }
                    owned_coll = None;
                    done.push(format!("removed from {old}"));
                }
                Err(Fail::Retry(m)) | Err(Fail::Refuse(m)) => return fail(m, &pid, owned_coll, owned_tags),
            }
        }
        if let Some(newc) = &p.add_to {
            let cid = desired_info.get("id").and_then(|i| i.as_str()).unwrap_or("").to_string();
            let Some(src) = conditions_source(&desired_info) else { return fail(format!("collection {newc} has no conditions source to add the product to"), &pid, owned_coll, owned_tags) };
            if let Err(m) = step(shopify(env, token, COLLECTION_UPDATE, json!({"c": selection_input(&cid, &src, &pid, true)})).await, "collectionUpdate") {
                return fail(m, &pid, owned_coll, owned_tags);
            }
            done.push(format!("added to {newc}"));
        }
        owned_coll = p.applied_collection.clone();
        let detail = if done.is_empty() { "already up to date".to_string() } else { done.join("; ") };
        SyncResult { outcome: "synced", product_id: Some(pid), applied_collection: owned_coll, applied_tags: owned_tags, detail }
    }

    async fn report(env: &Env, row: &Value, wid: &str, r: &SyncResult) -> Step<()> {
        xano_post(env, "shopify_sync/result", &json!({
            "webflow_id": wid, "outcome": r.outcome,
            "seen_updated_at": row.get("updated_at").cloned().unwrap_or(json!(0)),
            "shopify_product_id": r.product_id, "applied_collection": r.applied_collection.clone().unwrap_or_default(),
            "applied_tags": r.applied_tags, "detail": r.detail.chars().take(1000).collect::<String>(),
        })).await.map(|_| ())
    }

    // ---- Circuit breaker ----------------------------------------------------------------

    const BREAKER_KEY: &str = "breaker:shopify_sync";

    fn breaker_settings(env: &Env) -> crate::breaker::Breaker {
        let get = |k: &str| env.var(k).ok().map(|v| v.to_string());
        crate::breaker::Breaker::from_settings(get("SYNC_BREAKER_MAX_FAILURE_SHARE").as_deref(), get("SYNC_BREAKER_MIN_BATCH").as_deref())
    }

    async fn open_trip(env: &Env) -> Option<crate::breaker::Trip> {
        let kv = env.kv("SHOPIFY_CACHE").ok()?;
        let text = kv.get(BREAKER_KEY).text().await.ok()??;
        serde_json::from_str(&text).ok()
    }

    /// Open the breaker: store the trip (no expiry: it stays open until reset) and record it in Xano.
    async fn trip(env: &Env, phase: &str, failed: usize, total: usize, b: crate::breaker::Breaker, reasons: &[String]) -> Step<()> {
        let t = crate::breaker::Trip { scope: "shopify_sync".into(), phase: phase.into(), failed, total, threshold: b.max_failure_share,
            reasons: crate::breaker::sample_reasons(reasons, 5), tripped_at_ms: Date::now().as_millis() };
        let kv = env.kv("SHOPIFY_CACHE").map_err(|e| Fail::Retry(e.to_string()))?;
        kv.put(BREAKER_KEY, serde_json::to_string(&t).unwrap_or_default()).map_err(|e| Fail::Retry(e.to_string()))?
            .execute().await.map_err(|e| Fail::Retry(e.to_string()))?;
        console_error!("shopify sync breaker TRIPPED in {phase}: {failed} of {total} failed (threshold {})", b.max_failure_share);
        xano_post(env, "shopify_sync/breaker", &json!({"event": "tripped", "phase": phase, "failed": failed, "total": total,
            "threshold": b.max_failure_share, "reasons": t.reasons})).await.map(|_| ())
    }

    async fn run_sync(env: &Env) -> Step<u32> {
        if let Some(t) = open_trip(env).await {
            console_error!("shopify sync skipped: breaker open since {} ({} of {} failed in {}); reset with POST /breaker/reset", t.tripped_at_ms, t.failed, t.total, t.phase);
            return Ok(0);
        }
        let pending = xano_post(env, "shopify_sync/pending", &json!({"limit": 25})).await?;
        let rows: Vec<Value> = pending.get("items").and_then(|i| i.as_array()).cloned()
            .or_else(|| pending.as_array().cloned()).unwrap_or_default();
        if rows.is_empty() { return Ok(0); }
        let token = shopify_token(env).await?;
        let b = breaker_settings(env);

        // Phase 1, read-only: prepare every item. Nothing is written yet.
        let mut prepared: Vec<(&Value, String, Prep)> = Vec::new();
        for row in &rows {
            let Some(wid) = row.get("webflow_id").and_then(|w| w.as_str()) else { continue };
            prepared.push((row, wid.to_string(), prepare_one(env, &token, row).await));
        }
        let total = prepared.len();
        let reasons: Vec<String> = prepared.iter().filter_map(|(_, _, p)| match p { Prep::Done(r) if r.outcome != "synced" => Some(r.detail.clone()), _ => None }).collect();
        if b.trips(reasons.len(), total) {
            // Send nothing: every item stays pending, the breaker stays open until reset.
            trip(env, "prepare", reasons.len(), total, b, &reasons).await?;
            return Ok(0);
        }

        // Phase 2: report the ones decided without writes, apply the rest; stop if failures pass the threshold.
        let mut failed = prepared.iter().filter(|(_, _, p)| p.failed()).count();
        let mut failures = reasons;
        let mut n = 0;
        for (row, wid, p) in prepared {
            let r = match p {
                Prep::Done(r) => r,
                Prep::Ready(ready) => {
                    if b.trips(failed, total) {
                        trip(env, "apply", failed, total, b, &failures).await?;
                        return Ok(n); // the rest stay pending; what was written is already recorded
                    }
                    let r = apply_one(env, &token, ready).await;
                    if r.outcome != "synced" { failed += 1; failures.push(r.detail.clone()); }
                    r
                }
            };
            report(env, row, &wid, &r).await?;
            n += 1;
        }
        Ok(n)
    }

    /// Bearer ADMIN_TOKEN (at least 32 characters), compared as SHA-256 digests.
    fn admin_ok(req: &Request, env: &Env) -> Result<bool> {
        use sha2::{Digest, Sha256};
        let given = req.headers().get("authorization")?.unwrap_or_default();
        let given = given.strip_prefix("Bearer ").unwrap_or("").to_string();
        let expected = env.secret("ADMIN_TOKEN")?.to_string();
        Ok(expected.len() >= 32 && Sha256::digest(given.as_bytes()) == Sha256::digest(expected.as_bytes()))
    }

    /// GET /breaker: is the sync stopped, and why. POST /breaker/reset: close it after a person has looked.
    async fn breaker_route(req: &Request, env: &Env) -> Result<Response> {
        if !admin_ok(req, env)? { return Response::error("unauthorized", 401); }
        if req.method() == Method::Get {
            return match open_trip(env).await {
                Some(t) => Response::from_json(&json!({"open": true, "trip": t})),
                None => Response::from_json(&json!({"open": false})),
            };
        }
        let was = open_trip(env).await;
        env.kv("SHOPIFY_CACHE")?.delete(BREAKER_KEY).await?;
        if let Some(t) = &was {
            let _ = xano_post(env, "shopify_sync/breaker", &json!({"event": "reset", "phase": t.phase, "failed": t.failed, "total": t.total,
                "threshold": t.threshold, "reasons": t.reasons})).await;
        }
        Response::from_json(&json!({"open": false, "was_open": was.is_some()}))
    }

    // ---- Barcode audit ------------------------------------------------------------------

    async fn run_audit(env: &Env) -> Step<Value> {
        use crate::audit::{audit, VariantRow};
        let token = shopify_token(env).await?;
        // Products that legitimately have no GTIN: product types (prefix) and tags, case-insensitive
        let list = |k: &str| -> Vec<String> { env.var(k).map(|v| v.to_string()).unwrap_or_default()
            .split(',').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).collect() };
        let (exempt_types, exempt_tags) = (list("GTIN_EXEMPT_PRODUCT_TYPES"), list("GTIN_EXEMPT_TAGS"));
        let mut rows = Vec::new();
        // Vendor per product, to find one vendor spelled several ways
        let mut vendor_of: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
        let mut after: Option<String> = None;
        for _ in 0..200 {
            let data = shopify(env, &token, crate::shopify::AUDIT_PAGE, json!({"after": after})).await?;
            let page = data.get("productVariants").cloned().unwrap_or(Value::Null);
            for v in page.get("nodes").and_then(|n| n.as_array()).cloned().unwrap_or_default() {
                let s = |p: &str| v.pointer(p).and_then(|x| x.as_str()).unwrap_or("").to_string();
                let vt = s("/title");
                let title = if vt.is_empty() || vt == "Default Title" { s("/product/title") } else { format!("{} / {vt}", s("/product/title")) };
                let ptype = s("/product/productType").to_lowercase();
                let tags: Vec<String> = v.pointer("/product/tags").and_then(|t| t.as_array()).map(|a| a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_lowercase())).collect()).unwrap_or_default();
                vendor_of.insert(s("/product/id"), s("/product/vendor").trim().to_string());
                let exempt = exempt_types.iter().any(|p| ptype.starts_with(p.as_str())) || exempt_tags.iter().any(|x| tags.contains(x));
                rows.push(VariantRow { exempt, product_id: s("/product/id"), variant_id: s("/id"), sku: s("/sku"), title,
                    barcodes: v.pointer("/barcodes/nodes").and_then(|n| n.as_array()).map(|a| a.iter()
                        .filter_map(|b| b.get("value").and_then(|x| x.as_str()).map(str::to_string)).collect()).unwrap_or_default() });
            }
            let next = page.pointer("/pageInfo/hasNextPage").and_then(|b| b.as_bool()).unwrap_or(false);
            after = page.pointer("/pageInfo/endCursor").and_then(|c| c.as_str()).map(str::to_string);
            if !next { break; }
        }
        let prefixes: Vec<String> = env.var("GS1_COMPANY_PREFIXES").map(|v| v.to_string()).unwrap_or_default()
            .split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
        let (problems, by_issue, exempt_ok) = audit(&rows, &prefixes);
        let mut vendor_counts: std::collections::BTreeMap<String, u32> = std::collections::BTreeMap::new();
        for v in vendor_of.values() { *vendor_counts.entry(v.clone()).or_insert(0) += 1; }
        let vendor_names = crate::vendors::vendor_variants(&vendor_counts);
        let run_id = format!("audit-{}", Date::now().as_millis());
        let shop = var(env, "SHOPIFY_SHOP")?;
        let chunks: Vec<&[crate::audit::Problem]> = if problems.is_empty() { vec![&[]] } else { problems.chunks(500).collect() };
        for (i, chunk) in chunks.iter().enumerate() {
            xano_post(env, "gtin_audit/report", &json!({"run_id": run_id, "shop": shop, "variants_checked": rows.len(), "exempt_ok": exempt_ok,
                "problems": chunk, "by_issue": by_issue, "vendor_names": vendor_names, "first_batch": i == 0})).await?;
        }
        Ok(json!({"run_id": run_id, "shop": shop, "variants_checked": rows.len(), "exempt_ok": exempt_ok, "problems": problems.len(), "by_issue": by_issue, "vendor_names": vendor_names}))
    }

    /// POST /audit with Authorization: Bearer <ADMIN_TOKEN>: run the barcode audit now.
    async fn audit_on_demand(req: &Request, env: &Env) -> Result<Response> {
        if !admin_ok(req, env)? { return Response::error("unauthorized", 401); }
        match run_audit(env).await {
            Ok(summary) => Response::from_json(&summary),
            Err(Fail::Retry(m)) | Err(Fail::Refuse(m)) => Response::error(m, 502),
        }
    }

    #[event(scheduled)]
    async fn scheduled(event: ScheduledEvent, env: Env, _ctx: ScheduleContext) {
        if event.cron() == "0 6 * * *" {
            match run_audit(&env).await {
                Ok(s) => console_log!("gtin audit: {s}"),
                Err(Fail::Retry(m)) | Err(Fail::Refuse(m)) => console_error!("gtin audit failed: {m}"),
            }
        } else {
            match run_sync(&env).await {
                Ok(n) => console_log!("shopify sync: {n} items"),
                Err(Fail::Retry(m)) | Err(Fail::Refuse(m)) => console_error!("shopify sync failed: {m}"),
            }
        }
    }
}
