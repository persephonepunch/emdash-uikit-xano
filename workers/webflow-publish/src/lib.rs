pub mod gtin;
pub mod webhook;

#[cfg(target_arch = "wasm32")]
mod worker_entry {
    use crate::webhook::{verify, Event, Item};
    use worker::*;

    #[event(fetch)]
    async fn fetch(mut req: Request, env: Env, _ctx: Context) -> Result<Response> {
        if req.method() != Method::Post || req.path() != "/webflow" {
            return Response::error("not found", 404);
        }
        let h = req.headers();
        let ts = h.get("x-webflow-timestamp")?.unwrap_or_default();
        let sig = h.get("x-webflow-signature")?.unwrap_or_default();
        let body = req.text().await?; // the raw body, exactly as signed
        let secret = env.secret("WEBFLOW_WEBHOOK_SECRET")?.to_string();
        if verify(&secret, &ts, &body, &sig, Date::now().as_millis()).is_err() {
            return Response::error("unauthorized", 401);
        }
        let event: Event = serde_json::from_str(&body).map_err(|e| Error::RustError(e.to_string()))?;

        match event.trigger_type.as_str() {
            "collection_item_published" => {
                // Read the live item from Webflow, not the webhook body: Webflow is the source.
                let url = format!("https://api.webflow.com/v2/collections/{}/items/{}/live",
                                  event.payload.collection_id, event.payload.id);
                let headers = Headers::new();
                headers.set("authorization", &format!("Bearer {}", env.secret("WEBFLOW_TOKEN")?))?;
                let mut res = Fetch::Request(Request::new_with_init(&url,
                    RequestInit::new().with_headers(headers))?).send().await?;
                let item: Item = match serde_json::from_str(&res.text().await?) {
                    Ok(i) => i,
                    Err(e) => return Response::error(format!("invalid item: {e}"), 422),
                };
                forward(&env, "published", &item.id, Some(&item)).await
            }
            "collection_item_unpublished" | "collection_item_deleted" =>
                forward(&env, "unpublished", &event.payload.id, None).await,
            _ => Response::ok("ignored"),
        }
    }

    // Hand the checked item to Xano; it validates again before storing.
    async fn forward(env: &Env, kind: &str, id: &str, item: Option<&Item>) -> Result<Response> {
        let body = serde_json::json!({
            "type": kind, "webflow_id": id,
            "name": item.map(|i| i.field_data.name.as_str()),
            "slug": item.map(|i| i.field_data.slug.as_str()),
            "gtin": item.map(|i| i.field_data.gtin.as_str()),
            "last_published": item.and_then(|i| i.last_published.as_deref()),
        }).to_string();
        let headers = Headers::new();
        headers.set("content-type", "application/json")?;
        headers.set("idempotency-key", &format!("webflow:{id}:{kind}"))?;
        headers.set("authorization", &format!("Bearer {}", env.secret("XANO_API_KEY")?))?;
        let url = env.var("XANO_ITEMS_URL")?.to_string();
        let res = Fetch::Request(Request::new_with_init(&url, RequestInit::new()
            .with_method(Method::Post).with_headers(headers).with_body(Some(body.into())))?).send().await?;
        Response::ok(format!("{kind}: xano {}", res.status_code()))
    }
}
