pub mod fields;
pub mod gtin;
pub mod webhook;

#[cfg(target_arch = "wasm32")]
mod worker_entry {
    use crate::webhook::{verify, Event, Item};
    use worker::*;

    use crate::webhook::status_for_xano;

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
            return Response::error("unauthorized", 401); // not logged: the caller isn't Webflow
        }
        let event: Event = match serde_json::from_str(&body) {
            Ok(e) => e,
            Err(e) => return Response::error(format!("invalid event: {e}"), 400),
        };

        match event.trigger_type.as_str() {
            "collection_item_published" => {
                // Read the live item from Webflow, not the webhook body: Webflow is the source.
                let url = format!("https://api.webflow.com/v2/collections/{}/items/{}/live",
                                  event.payload.collection_id.as_str(), event.payload.id.as_str());
                let headers = Headers::new();
                headers.set("authorization", &format!("Bearer {}", env.secret("WEBFLOW_TOKEN")?))?;
                let mut res = Fetch::Request(Request::new_with_init(&url,
                    RequestInit::new().with_headers(headers))?).send().await?;
                if !(200..300).contains(&res.status_code()) {
                    // Webflow token, scope or item problem: let Webflow retry, don't call it invalid data.
                    return Response::error(format!("webflow api {}", res.status_code()), 502);
                }
                match serde_json::from_str::<Item>(&res.text().await?) {
                    Ok(item) => forward(&env, "published", item.id.as_str(), Some(&item), None).await,
                    Err(e) => {
                        // Refused in Rust: log it in Xano (webflow_events), then tell Webflow.
                        let reason = format!("invalid item: {e}");
                        let _ = forward(&env, "refused", event.payload.id.as_str(), None, Some(&reason)).await;
                        Response::error(reason, 422)
                    }
                }
            }
            "collection_item_unpublished" | "collection_item_deleted" =>
                forward(&env, "unpublished", event.payload.id.as_str(), None, None).await,
            _ => Response::ok("ignored"),
        }
    }

    // Hand the checked item to Xano; it validates again, stores it and logs the call
    // in webflow_events. Xano's answer decides what Webflow sees.
    async fn forward(env: &Env, kind: &str, id: &str, item: Option<&Item>, reason: Option<&str>) -> Result<Response> {
        let body = serde_json::json!({
            "type": kind, "webflow_id": id,
            "name": item.map(|i| i.field_data.name.as_str()),
            "slug": item.map(|i| i.field_data.slug.as_str()),
            "gtin": item.map(|i| i.field_data.gtin.as_str()),
            "last_published": item.and_then(|i| i.last_published.as_ref().map(|t| t.as_str())),
            "reason": reason,
        }).to_string();
        let headers = Headers::new();
        headers.set("content-type", "application/json")?;
        headers.set("idempotency-key", &format!("webflow:{id}:{kind}"))?;
        headers.set("authorization", &format!("Bearer {}", env.secret("XANO_API_KEY")?))?;
        let url = env.var("XANO_ITEMS_URL")?.to_string();
        let mut res = match Fetch::Request(Request::new_with_init(&url, RequestInit::new()
            .with_method(Method::Post).with_headers(headers).with_body(Some(body.into())))?).send().await {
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
