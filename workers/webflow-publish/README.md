# Webflow publish Worker (Rust)

An optional, separate Cloudflare Worker for sites whose product content is written in Webflow rather than in EmDash. It takes two signed Webflow webhooks:

- **The onboarding form** (`form_submission`): checks every field and creates a **draft** item in Webflow for an editor to review.
- **Publish** (`collection_item_published`): reads the live item, its category and tags, checks every rule, builds the schema.org JSON-LD and hands the record to Xano, which checks the same rules again before storing it.

And two scheduled jobs against your Shopify store:

- **Shopify sync** (every 5 minutes): finds each published item's product by its GTIN barcode and applies the category's collection and the tags, removing only what it added itself. A **circuit breaker** plans the whole run read-only first; if more than 20% fails it writes nothing and stops the sync until `POST /breaker/reset`.
- **Barcode audit** (daily, or `POST /audit`): lists every variant whose barcode needs cleaning before Amazon, Google Merchant or an agent can use it: missing, spreadsheet-mangled, leading zeros lost, bad check digit, placeholders, restricted or coupon ranges, not your GS1 prefix, duplicates; and one vendor spelled several ways. Read-only.

It is written in Rust and compiled to WebAssembly with [workers-rs](https://github.com/cloudflare/workers-rs). The point is the types: a GTIN is a `Gtin14`, an image is an `ImageRef` that can't exist without alt text, a description is `RichText` that can't hold a script. A bad value is refused when the JSON is parsed, instead of three systems later.

**[PUBLISHING-RULES.md](PUBLISHING-RULES.md)** lists every check and rule: the onboarding form's attributes (Gate 1), who may call, each field's rule and error, the category and tag joins to Shopify, the JSON-LD, what Webflow is told, what is logged, the settings, what isn't tested yet, and how to change a rule.

## What it does

`POST /webflow`

| Webflow trigger | What happens |
|---|---|
| `form_submission` from the onboarding form | Parses the form fields with the same types, checks image hosts, looks up the category by slug, creates a draft in the Products Collection. One draft per submission (KV `FORM_SEEN`). Logs `form_drafted` or `form_refused` in Xano |
| `collection_item_published` in Products | Reads the live item, the referenced category and the live Tags Collection; checks every rule; builds JSON-LD; POSTs the record to `XANO_ITEMS_URL` |
| `collection_item_unpublished`, `collection_item_deleted` in Products | POSTs a removal |
| Anything else, another form or another Collection | `200 ignored` |

| Response | When |
|---|---|
| `200` | Stored, drafted or ignored |
| `400` | The body isn't a Webflow event |
| `401` | Bad signature or stale timestamp. Not logged: the caller isn't Webflow |
| `422` | Refused by a rule. The Worker logs its own refusals in Xano first; Xano logs its own |
| `502` | Webflow's API or Xano failed, so Webflow retries |

A failure is never reported to Webflow as success.

## Code

| File | Holds |
|---|---|
| `src/gtin.rs` | `Gtin14` |
| `src/fields.rs` | `WebflowId`, `Name`, `Slug`, `Timestamp`, `Mpn`, `Brand`, `GtinExemption` and the identity rule |
| `src/content.rs` | `ImageRef` (https URL, alt text required), image host check, `RichText` (tag and attribute allowlist, plain text for JSON-LD), `product_jsonld` |
| `src/joins.rs` | Categories and Tags items, `ShopifyHandle`, `TagName`, resolving references against the live Collections |
| `src/form.rs` | The onboarding form's fields and the draft item it becomes |
| `src/webhook.rs` | Signature check (any of several secrets), event shapes, the Products item |
| `src/shopify.rs` | The GTIN barcode join, the sync plan (add and remove only what the sync owns), the Admin GraphQL operations |
| `src/breaker.rs` | The circuit breaker: when a run trips, what's recorded |
| `src/audit.rs` | The barcode audit's checks and suggestions |
| `src/vendors.rs` | Vendor names that are one vendor spelled several ways |
| `src/lib.rs` | The Worker: routes, scheduled jobs, Webflow and Shopify API calls, forwarding to Xano |

## Signature

Webflow sends `x-webflow-timestamp` (milliseconds) and `x-webflow-signature`, the hex HMAC-SHA256 of `{timestamp}:{body}`. The check uses the raw body as received and compares in constant time. ([Webflow: working with webhooks](https://developers.webflow.com/data/docs/working-with-webhooks))

- Webhooks created with a site token after 14 April 2025 **each have their own secret**, returned once as `secretKey`. Put every webhook's secret in `WEBFLOW_WEBHOOK_SECRETS`, comma-separated.
- Webhooks created by an OAuth app are signed with the app's client secret.
- **Webhooks created in the Webflow dashboard are not signed,** so create them through the API.

## Set up

1. In Webflow, create the **Products**, **Categories** and **Tags** Collections with the fields in PUBLISHING-RULES.md (sections 2 and 3), and the **Onboarding** form with the inputs and attributes in its Gate 1 section.
2. Configure and deploy:

```bash
rustup target add wasm32-unknown-unknown
cd workers/webflow-publish
cargo test
npx wrangler kv namespace create FORM_SEEN        # put the id in wrangler.jsonc
# set the vars in wrangler.jsonc: XANO_ITEMS_URL, the three Collection ids, ONBOARDING_FORM_NAME, IMAGE_HOSTS
npx wrangler secret put WEBFLOW_TOKEN             # site token with CMS:read and CMS:write
npx wrangler secret put XANO_API_KEY
npx wrangler kv namespace create SHOPIFY_CACHE     # put the id in wrangler.jsonc; set SHOPIFY_SHOP and GS1_COMPANY_PREFIXES
npx wrangler secret put SHOPIFY_CLIENT_ID          # Dev Dashboard app: read_products, write_products
npx wrangler secret put SHOPIFY_CLIENT_SECRET
npx wrangler secret put ADMIN_TOKEN                # for POST /audit
npx wrangler deploy
```

3. Create the webhooks through the Webflow API (`POST /v2/sites/{site_id}/webhooks`), pointing at `https://webflow-publish.<your-subdomain>.workers.dev/webflow`: `form_submission` (filtered to the onboarding form), `collection_item_published`, `collection_item_unpublished`, `collection_item_deleted`. Then `npx wrangler secret put WEBFLOW_WEBHOOK_SECRETS` with their `secretKey` values, comma-separated.
4. Run the audit first (`curl -X POST https://webflow-publish.<your-subdomain>.workers.dev/audit -H "authorization: Bearer $ADMIN_TOKEN"`); it only reads. Clean what it lists, then submit the form once and publish one item; check `webflow_events`, then the product in Shopify after the next sync.

## The Xano side

The endpoint behind `XANO_ITEMS_URL` checks the Bearer token (only its SHA-256 is stored), runs the same rules again, upserts `webflow_items` by `webflow_id`, and adds one row per call to the append-only `webflow_events` before returning any error. PUBLISHING-RULES.md sections 2 to 7 list what it checks and keeps.

## Tested

- `cargo test`: 36 tests, including vendor-name groups (case and punctuation, a short name that starts a longer one, different vendors kept apart, the suggestion: shortest name, capitalized), the circuit breaker (trips on share, not count; too small a run never trips; safe defaults), including the identity rule (a GTIN or an exemption, never both, never neither; an MPN needs a brand), exempt items in the audit, JSON-LD without a GTIN, the barcode audit (every issue, suggestions that never fix, duplicates across products) and the sync plan (removes only what it added; category change; unpublish; already in the collection).
- Earlier tests: GTIN, ids, names, slugs, timestamps; images with alt text and the host allowlist; the rich-text allowlist (scripts, event handlers, `javascript:` and `http:` links, images, iframes, comments and styles refused); plain text and JSON-LD; the onboarding form (padding, a GTIN sent as a number, missing alt text, unknown fields, empty optional inputs); tag and category resolution (unpublished, a comma in a tag, a capital in a Shopify handle); several webhook secrets; Xano status mapping.
- `wrangler deploy --dry-run`: 976 KiB, 309 KiB gzipped.
- The sync and audit Xano endpoints against the live instance: pending list; a result marks the row synced; a stale result (Webflow changed the item mid-sync) keeps it pending; bad product ids, handles and tags refused; an audit report stored, a report with an unknown issue writes nothing. The Worker run locally: the sync cron reads Xano (and logs and retries when Xano is down), `/audit` refuses without the admin token.
- The Worker running locally with **signed test webhooks** against the live Xano endpoint: unsigned, wrong secret and stale timestamp 401; not an event 400; another form and another Collection ignored; a form GTIN sent as a number, a missing hero alt and an image host not allowed 422 and logged in Xano as `form_refused`; unpublish stored. Calls that need Webflow's API returned 502 with a test token, as designed.
- The Xano endpoint, 19 cases with the full record: complete items stored; missing or blank alt, http images, 26 more images, rich text with a script, `onclick`, `<img>`, a `javascript:` or `http:` link or `style`, a Shopify handle with a capital, a tag with a comma, and JSON-LD with the wrong GTIN or type all refused and logged.
- The breaker, end to end against the live Xano endpoint and a real store (read-only): six items whose GTINs aren't in the store tripped it in the prepare phase (6 of 6), nothing was written and every item stayed pending, the next run was skipped, `GET /breaker` showed the trip, `/breaker` refused requests without the admin token, `POST /breaker/reset` closed it, and Xano recorded the trip and the reset.
- **Not yet tested against a live Webflow site or with Shopify write access.** Creating the draft and reading the live item, category and tags haven't run against Webflow's API, and what Webflow sends for a form file upload is unconfirmed. See PUBLISHING-RULES.md section 9.

## More

The [Keys, TLS and GTINs knowledge base](https://files.ysl150.com/runbooks/keys-tls-gtin/#rust-and-webflow-a-typed-worker-for-the-publish-webhook) explains where this sits in the publishing pipeline.
