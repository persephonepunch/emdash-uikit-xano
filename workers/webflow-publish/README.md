# Webflow publish Worker (Rust)

An optional, separate Cloudflare Worker for sites whose content is written in Webflow rather than in EmDash. Webflow sends a signed webhook when a Collection item is published; this Worker checks it, reads the live item back from Webflow and checks its types, then hands it to Xano. Xano validates again before storing it.

It is written in Rust and compiled to WebAssembly with [workers-rs](https://github.com/cloudflare/workers-rs). The point is the types: a GTIN is a `Gtin14`, 14 digits of text with the check digit verified, so a GTIN that arrives as a number or with its leading zeros stripped is refused here instead of three systems later.

## What it does

`POST /webflow`

| Webflow trigger | What happens |
|---|---|
| `collection_item_published` | Reads `GET /v2/collections/{collection}/items/{item}/live`, parses `fieldData` into a struct that refuses unknown fields, checks the GTIN, POSTs it to `XANO_ITEMS_URL` |
| `collection_item_unpublished`, `collection_item_deleted` | POSTs a removal to `XANO_ITEMS_URL` |
| Anything else | `200 ignored` |

| Response | When |
|---|---|
| `401` | Missing or wrong `x-webflow-signature`, or `x-webflow-timestamp` more than 5 minutes off |
| `422` | The live item doesn't fit the struct, for example a bad GTIN |

Each request to Xano carries `idempotency-key: webflow:{item}:{published|unpublished}`, so Xano can ignore Webflow's retries.

## Signature

Webflow sends `x-webflow-timestamp` (milliseconds) and `x-webflow-signature`, the hex HMAC-SHA256 of `{timestamp}:{body}`. The check uses the raw body as received and compares in constant time. ([Webflow: working with webhooks](https://developers.webflow.com/data/docs/working-with-webhooks))

- Webhooks created with a site token after 14 April 2025 each have their own secret, returned once as `secretKey` when you create them through the API.
- Webhooks created by an OAuth app are signed with the app's client secret.
- **Webhooks created in the Webflow dashboard are not signed,** so create the webhook through the API.

## Fields

`src/webhook.rs` expects a Collection with the fields `name`, `slug` and `gtin`. Change `ProductFields` to match your Collection's field slugs; keep `#[serde(deny_unknown_fields)]` and `Gtin14`.

## Set up

```bash
rustup target add wasm32-unknown-unknown
cd workers/webflow-publish
cargo test                                   # GTIN, typed-item and signature tests
npx wrangler secret put WEBFLOW_WEBHOOK_SECRET
npx wrangler secret put WEBFLOW_TOKEN        # site token with CMS:read
npx wrangler secret put XANO_API_KEY
# set XANO_ITEMS_URL in wrangler.jsonc
npx wrangler deploy
```

Then create the webhooks through the Webflow API (`POST /v2/sites/{site_id}/webhooks`) for the three triggers, pointing at `https://webflow-publish.<your-subdomain>.workers.dev/webflow`, and store the returned `secretKey` as `WEBFLOW_WEBHOOK_SECRET`.

## Tested

- `cargo test`: `00012345678905` round-trips as the same 14 characters, `012345678905` pads to it; `12345678905`, a wrong check digit, a GTIN sent as a JSON number and an unknown field are refused; a wrong secret, a changed body and a stale timestamp are refused.
- `wrangler deploy --dry-run` with `worker` 0.9.0: 405 KiB, 121 KiB gzipped.
- **Not yet tested against a live Webflow webhook.** Webflow's own examples sign `JSON.stringify` of the parsed body; this Worker checks the raw body, which should be the same bytes. Confirm with one real webhook before relying on it.

## More

The [Keys, TLS and GTINs knowledge base](https://files.ysl150.com/runbooks/keys-tls-gtin/#rust-and-webflow-a-typed-worker-for-the-publish-webhook) explains where this sits in the publishing pipeline.
