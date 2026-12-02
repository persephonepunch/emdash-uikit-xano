# Publishing rules: onboarding form → Webflow → Rust Worker → Xano → Shopify

Every check a product passes between the onboarding form, **Publish** in Webflow, and a row in Xano. Each field rule runs in the Rust Worker when the JSON is parsed, and again in Xano before anything is stored. A value that breaks a rule is **rejected, never corrected**: no lowercasing, trimming or guessing on the way in. The changes made on purpose are GS1's rule (a valid 8-, 12- or 13-digit GTIN is padded to 14 digits with leading zeros) and turning a form's plain-text description into paragraphs.

Checked against the code in this folder, the live Xano endpoint, and the Worker running locally with signed test webhooks, 2 December 2026.

## The flow

1. **Onboarding form** (Webflow form, Gate 1). On submit, Webflow sends a `form_submission` webhook.
2. **Worker, form route.** Checks the signature and every field, then creates a **draft** item in the Products Collection. Nothing reaches Xano's item table yet; the draft and any refusal are logged.
3. **An editor** reviews the draft in Webflow, adds tags if needed, and publishes.
4. **Worker, publish route.** Webflow sends `collection_item_published`. The Worker reads the live item, the referenced category and tags, checks every rule, builds the JSON-LD and sends the full record to Xano.
5. **Xano** checks the same rules again, stores the item in `webflow_items` and logs the call in `webflow_events`.

## The gates, in order

| Gate | Where | What it does | Can it be bypassed? |
|---|---|---|---|
| **Gate 1: browser** | The onboarding form (`pattern=`, `maxlength`, `required`, a check-digit script) | Stops a person typing a bad value before submit | **Yes.** It helps the person typing; it protects nothing |
| **Gate 4: request** | Worker, then Xano | Signature and timestamp from Webflow; the Worker's token at Xano | No |
| **Gate 5: data shape** | Rust types in the Worker | Every field rule, when the JSON is parsed | No |
| **Gate 5 again** | Xano endpoint | The same rules, before anything is stored; every call logged | No |

Gate numbers follow the Gate 1–8 model in the [AI security middleware runbook](https://files.ysl150.com/runbooks/ai-security-middleware/).

## Gate 1: the onboarding form

Name the form **Onboarding** (or set `ONBOARDING_FORM_NAME`). Each input's **Name** in the Designer is the key the Worker reads, so the names below must match exactly. Add the attributes under **Element settings → Custom attributes**.

| Input name | Element | Attributes |
|---|---|---|
| `name` | Text | `required`, `minlength="1"`, `maxlength="256"` |
| `slug` | Text | `required`, `maxlength="256"`, `pattern="[a-z0-9]+(-[a-z0-9]+)*"`, `title="Lowercase letters, digits and single hyphens, e.g. blue-mug-12oz"` |
| `gtin` | **Text, never Number** | `inputmode="numeric"`, `autocomplete="off"`, `pattern="[0-9]{8}\|[0-9]{12,14}"`, `title="8, 12, 13 or 14 digits, as printed under the barcode"`, `data-gtin` |
| `gtin_exemption` | Select | Options: empty ("Has a GTIN"), `made_to_order`, `one_of_a_kind`. Fill in **either** `gtin` **or** this, never both |
| `mpn` | Text | `maxlength="70"`; the maker's model or part number |
| `brand` | Text | `maxlength="70"`; required when `mpn` is set |
| `description` | Textarea | `maxlength="5000"` (plain text; blank lines become paragraphs) |
| `hero_image` | File upload | `required`, `accept="image/jpeg,image/png,image/webp"` |
| `hero_alt` | Text | `required`, `maxlength="250"`, `title="Describe the image for someone who can't see it"` |
| `more_image_1` … `more_image_4` | File upload | `accept="image/jpeg,image/png,image/webp"` |
| `more_alt_1` … `more_alt_4` | Text | `maxlength="250"`; required by the Worker when its image is set |
| `category` | Select | Option values are the category **slugs** |

Any other input name is refused (`form: unknown field ...`). Tags aren't on the form: the editor adds them in Webflow before publishing.

- **GTIN as a Text input with `inputmode="numeric"`.** A `type="number"` input drops leading zeros. A form value that arrives as a JSON number is refused (`gtin: must be text`).
- **No `^` or `$` in `pattern`.** The browser anchors the whole value. Modern browsers compile `pattern` with the `v` flag; these patterns avoid characters that need escaping there.
- **The check digit needs a script.** Add before `</body>`:

```html
<script>
// Gate 1: GTIN check digit in the browser. Convenience only; the Worker and Xano decide.
function gtinOk(v) {
  if (!/^([0-9]{8}|[0-9]{12,14})$/.test(v)) return false;
  const d = v.padStart(14, "0");
  let sum = 0;
  for (let i = 0; i < 13; i++) sum += Number(d[i]) * (i % 2 === 0 ? 3 : 1);
  return (10 - (sum % 10)) % 10 === Number(d[13]);
}
document.querySelectorAll("input[data-gtin]").forEach((el) => {
  el.addEventListener("input", () => {
    el.setCustomValidity(el.value === "" || gtinOk(el.value) ? "" : "Check digit doesn't match. Re-read the barcode number.");
  });
});
</script>
```

Tested: `gtinOk` gives the expected answer for 9 values, and the `pattern` values behave the same when compiled the way browsers do (anchored, `v` flag).

**Gate 1 is not a security check.** Anyone can turn off the script, edit the HTML or post to the endpoint directly. Everything after this point assumes the form was bypassed.

## 1. Who may call (Gate 4: request)

| Check | Where | Rule | If it fails |
|---|---|---|---|
| Webflow signature | Worker | `x-webflow-signature` is the hex HMAC-SHA256 of `{timestamp}:{raw body}`, compared in constant time, against any secret in `WEBFLOW_WEBHOOK_SECRETS` (each webhook created with a site token has its own secret) | `401`, not logged |
| Timestamp | Worker | `x-webflow-timestamp` (milliseconds) within 5 minutes of now | `401`, not logged |
| Event shape | Worker | Body is a Webflow event with a `triggerType` | `400`, not logged |
| Which form, which Collection | Worker | Form name is `ONBOARDING_FORM_NAME`; item events are for `PRODUCTS_COLLECTION_ID` | `200 ignored` |
| Worker token | Xano | `Authorization: Bearer <token>`; only its SHA-256 is stored in Xano; at least 32 characters | `403`, not logged |

## 2. Field rules (Gate 5: data shape)

| Field (Webflow slug → Xano) | Rule | Rust type | Error |
|---|---|---|---|
| `id` → `webflow_id` | 24 lowercase hex characters | `WebflowId` | `webflow_id: must be 24 lowercase hex characters` |
| `name` | 1 to 256 characters (not bytes), not only spaces, no control characters | `Name` | `name: 1 to 256 characters, no control characters` |
| `slug` | `^[a-z0-9]+(-[a-z0-9]+)*$`, 1 to 256 characters; not lowercased | `Slug` | `slug: lowercase letters, digits and single hyphens, 1 to 256 characters` |
| `gtin` | A GTIN, **or empty with `gtin-exemption`**. Text, never a number. Worker: 8, 12, 13 or 14 digits, padded to 14, check digit. Xano: exactly 14 digits plus the check digit | `Option<Gtin14>` | `gtin: must be 14 digits as text` / `gtin: check digit does not match` |
| `gtin-exemption` | Why there is no GTIN: `made_to_order` or `one_of_a_kind`. Set exactly when `gtin` is empty: **a GTIN or an exemption, never both, never neither** | `Option<GtinExemption>` | `gtin: required, or set gtin-exemption ...` / `gtin and gtin-exemption are both set ...` |
| `mpn` | Optional manufacturer part number, 1 to 70 characters (Google Merchant's limit). Only unique within its brand, so it needs `brand` | `Option<Mpn>` | `mpn: 1 to 70 characters ...` / `brand: required with an mpn` |
| `brand` | Optional, 1 to 70 characters: the name the product is **sold under** (not necessarily the supplier) | `Option<Brand>` | `brand: 1 to 70 characters ...` |
| `lastPublished` → `last_published` | Empty, or ISO 8601 with a time zone | `Option<Timestamp>` | `last_published: ISO 8601 with a time zone` |
| `hero-image` → `hero_image` | **Required.** `{url, alt}`: https URL with a host, at most 2048 characters, no user or password in it, host in `IMAGE_HOSTS`; alt 1 to 250 characters, not only spaces, no control characters | `ImageRef` | `image url: ...` / `image url: host X is not allowed` / `alt: required, 1 to 250 characters, no control characters` |
| `more-images` → `more_images` | Optional, at most 25 (Webflow's multi-image limit), each with the same rules as the hero, **alt required on each** | `Vec<ImageRef>` | `more_images: at most 25` |
| `description` → `description_html` | Optional rich text, at most 20,000 characters. Tags allowed: `p`, `h2`–`h6`, `blockquote`, `ul`, `ol`, `li`, `strong`, `em`, `b`, `i`, `a`, `br`. Attributes allowed: `href` (on `a` only, `https:` or `mailto:`), `target`, `rel`, `id`. No comments, scripts, styles, images, iframes or event handlers | `RichText` | `description: tag <x> is not allowed`, `...attribute x is not allowed`, `...links must be https: or mailto:` |
| `category` | Optional Reference to the Categories Collection; must be a published item that passes its own rules | `Option<WebflowId>` → `CategoryItem` | `category: X is not published` |
| `tags` | Optional Multi-reference to the Tags Collection, at most 25; every one must be a published tag that passes its rules (one bad tag refuses the item, it isn't dropped) | `Vec<WebflowId>` → `TagItem` | `tags: X is not a published tag` |
| Any other field | Refused: the struct denies unknown fields, so a field added in Webflow must be added in code first | `deny_unknown_fields` | `invalid item: unknown field ...` |

Xano checks the same rules again. An empty Plain text field counts as not set. Xano clears the JSON-LD and category columns before each re-publish: it merges JSON objects on edit, which would otherwise keep an `mpn`, `brand`, `gtin14` or category the new version removed. For rich text, Xano checks the tag allowlist and refuses event handlers, `style`, `src`, `class`, `javascript:` and non-https links; the Worker's check is the stricter one (it also enforces the attribute allowlist).

### Worked GTIN examples

| Input | Worker | Xano |
|---|---|---|
| `"00012345678905"` | Accepted | Stored as `00012345678905` |
| `"012345678905"` (UPC-A) | Padded to `00012345678905` | Stored |
| `"12345678905"` (zeros stripped) | Refused | Refused |
| `12345678905` (JSON number) | Refused | Refused |
| `"00012345678904"` (wrong check digit) | Refused | Refused |

## 3. Joins: categories, tags and Shopify

Two Collections hold the shared lists:

| Collection | Fields (slugs) | Rules |
|---|---|---|
| **Categories** | `name`, `slug`, `shopify-collection` | `shopify-collection` is the Shopify **collection handle**: lowercase letters, digits and single hyphens, 1 to 255 characters |
| **Tags** | `name`, `slug` | The tag **name** is what Shopify stores as a product tag: 1 to 255 characters, **no commas** (Shopify splits tags on commas) |

On publish, the Worker reads the referenced category (`GET .../items/{id}/live`) and the live Tags Collection (100 per page, up to 1,000), and sends Xano the join keys:

| Xano column | Joins to Shopify |
|---|---|
| `gtin` | The variant **barcode** |
| `shopify_collection` | The collection **handle** |
| `shopify_tags` | The product **tags** |
| `category`, `tags` | The Webflow side of the join (id, slug, name), kept for the record |

Every stored publish or unpublish marks the row `pending`; the Shopify sync (section 11) applies the keys.

## 4. JSON-LD

The Worker builds a schema.org `Product` and Xano stores it in `jsonld`:

```json
{
  "@context": "https://schema.org",
  "@type": "Product",
  "name": "Blue mug",
  "gtin14": "00012345678905",
  "mpn": "M-2468",
  "brand": { "@type": "Brand", "name": "Example" },
  "image": ["https://cdn.prod.website-files.com/…/mug.jpg", "https://cdn.prod.website-files.com/…/top.jpg"],
  "description": "Hand-thrown & glazed. 12 oz",
  "category": "Mugs"
}
```

- `description` is the rich text as **plain text**: tags removed, common entities decoded, spaces collapsed, at most 5,000 characters.
- `image` takes the URLs, hero first. **Alt text stays on the page's `<img alt>`**; it isn't part of a Product's JSON-LD.
- `gtin14` is present **only when the item has a GTIN**; an exempt item has none (never an empty one). `mpn` and `brand` are present when set.
- Xano refuses a `jsonld` that isn't a `Product`, whose `gtin14` differs from the item's GTIN, or that has a `gtin14` when the item has none.

## 5. Event types

| Webflow trigger | Worker does | Logged in `webflow_events` as |
|---|---|---|
| `form_submission` (the onboarding form) | Checks the fields, creates a **draft** in Products (`isDraft: true`), remembers the submission id for 30 days so a retry doesn't make a second draft | `form_drafted` (stored) or `form_refused` |
| `collection_item_published` | Reads the live item, category and tags; all rules; JSON-LD; sends the full record | `published` (stored or refused by Xano), or `refused` (by the Worker) |
| `collection_item_unpublished`, `collection_item_deleted` | Sends the removal; the row is kept and marked unpublished | `unpublished` |
| Anything else, another form or another Collection | Nothing | Not logged |

## 6. What Webflow is told

| Answer | When | Counts as a failed delivery in Webflow |
|---|---|---|
| `200` | Stored, drafted, or ignored | No |
| `400` | The body isn't a Webflow event | Yes |
| `401` | Bad signature or stale timestamp | Yes |
| `422` | Refused by a rule (logged first) | Yes. A retry is refused and logged again until the data is fixed |
| `502` | Webflow's API or Xano failed (token, scope, 5xx, rate limit, unreachable) | Yes |

A failure is never reported to Webflow as success.

## 7. What is kept

| Table | Holds | Written when |
|---|---|---|
| `webflow_items` | Current state, one row per item: fields, images with alt text, rich text, category and tags, Shopify join keys, JSON-LD, published or unpublished | Only when every rule passes |
| `webflow_events` | History, append-only, never edited: event type, `stored` or `refused`, the reason, `worker` or `xano`, the GTIN as received, a SHA-256 of the content, the idempotency key | Every call that passes the Worker token check, **before** any error is returned |

## 8. Settings

| Setting | Kind | Value |
|---|---|---|
| `WEBFLOW_WEBHOOK_SECRETS` | Secret | Comma-separated: the `secretKey` of each webhook (form, published, unpublished, deleted) |
| `WEBFLOW_TOKEN` | Secret | Site token with `CMS:read` and `CMS:write` (the form route creates drafts) |
| `XANO_API_KEY` | Secret | The Worker's token for Xano |
| `XANO_ITEMS_URL` | Var | The Xano endpoint |
| `PRODUCTS_COLLECTION_ID`, `CATEGORIES_COLLECTION_ID`, `TAGS_COLLECTION_ID` | Vars | Webflow Collection ids |
| `ONBOARDING_FORM_NAME` | Var | The form's name in the Designer |
| `IMAGE_HOSTS` | Var | Allowed image hosts, comma-separated |
| `SYNC_BREAKER_MAX_FAILURE_SHARE`, `SYNC_BREAKER_MIN_BATCH` | Vars | The sync's circuit breaker: trip above this failure share (default 0.2), never below this many items (default 5) |
| `GTIN_EXEMPT_PRODUCT_TYPES`, `GTIN_EXEMPT_TAGS` | Vars | For the audit: product type prefixes and tags (comma-separated, any case) whose products legitimately have no GTIN, e.g. `Rugs` and `Custom Order` |
| `FORM_SEEN` | KV namespace | Submission ids already drafted |

Create every webhook through the API (`POST /v2/sites/{site_id}/webhooks`); dashboard webhooks aren't signed. The `form_submission` webhook can be filtered to the onboarding form by name.

## 9. Not checked, or not yet tested

- **Form uploads:** what Webflow sends for a file-upload input (expected: the file's URL) and which host it's on. Submit the form once and check the refusal reason or the draft before relying on it; add the host to `IMAGE_HOSTS` if needed.
- **Form values as numbers:** Webflow's own example shows a number for a phone field. A GTIN arriving as a number is refused, never guessed; if every submission is refused with `gtin: must be text`, the input isn't a Text input.
- **Live Webflow:** the routes were tested with signed test webhooks against the live Xano endpoint, not yet against a live Webflow site, so creating the draft and reading the live item, category and tags haven't run against Webflow's API.
- **Shopify:** the sync and the audit were tested with unit tests, the live Xano endpoints and the Worker run locally; not yet against a live store with real client credentials. Run the audit first (it only reads).
- **Uniqueness and GS1:** whether a GTIN or slug is unique across items, or registered with GS1.
- **Images inside rich text** are refused (`<img>` isn't allowed); use the hero and more-images fields.
- **Ordering:** an older retried event can arrive after a newer one. `webflow_events` keeps both; compare `last_published`.

## 11. Shopify sync: applying the join keys

Every 5 minutes the Worker asks Xano for up to 25 `pending` items and, for each one (an exempt item, with no GTIN, is marked `skipped` instead: the sync joins on GTIN):

1. **Finds the product by GTIN.** It searches the variant barcodes for the GTIN-14 and its shorter forms (GTIN-13, UPC-A, GTIN-8, when the dropped digits are zeros) and keeps only variants whose barcode really is that GTIN. No match is `not_found`; the same GTIN on two products is an `error` (the join is ambiguous; the audit lists it as `duplicate`).
2. **Reads what is there now:** the product's tags, and whether it is already in the category's collection.
3. **Applies only the difference**, and only ever removes what the sync added itself:

| Join key | Applied with | Owned by the sync |
|---|---|---|
| `shopify_tags` | `tagsAdd`, `tagsRemove` | Only tags that weren't on the product before. A tag from SAP or JDA that matches is left alone and never removed |
| `shopify_collection` | `collectionUpdate` → `sourcesToUpdate` → `inclusion.selectionsToAdd` / `selectionsToRemove` on the collection's first conditions source | Only if the product wasn't already in the collection |

4. **Reports back** to Xano (`shopify_sync/result`): the product id, the tags and collection the sync now owns, and what it did. Xano logs `shopify_synced` or `shopify_failed` in `webflow_events`.

| Case | What happens |
|---|---|
| Category changed | Removed from the old collection (if the sync added it), added to the new one |
| Item unpublished in Webflow | The sync's own tags and collection membership are removed; everything else on the product stays |
| Webflow changed the item while the sync ran | Xano keeps it `pending` (the result's `seen_updated_at` no longer matches) and the next run applies the new keys |
| A step fails half-way | Whatever was applied is recorded as owned, so a retry neither duplicates nor orphans it |
| Xano or Shopify unavailable | Logged; nothing is marked; the next run retries |
| More than 20% of a run fails | The breaker trips: nothing more is written, items stay pending, later runs are skipped until `POST /breaker/reset` |

**Circuit breaker.** A refused item is normal; a large share of one run refused is a systemic fault (a broken export, a changed API, a mapping error such as SKUs in the barcode column). The sync therefore runs in two phases:

1. **Prepare, read-only.** Every item in the run is matched and planned; nothing is written. If more than `SYNC_BREAKER_MAX_FAILURE_SHARE` of the run fails (default 0.2, i.e. more than 20%; runs smaller than `SYNC_BREAKER_MIN_BATCH`, default 5, never trip), the breaker **trips**: nothing is written to Shopify, no item results are reported (every item stays `pending`), and the trip is recorded in Xano `sync_breaker` with up to five sample reasons.
2. **Apply.** Items are written one by one. If failures pass the same threshold part-way, the run **stops**: what was already written is reported (so the sync's ownership record stays accurate), the rest stay `pending`, and the breaker trips.

A tripped breaker **stays open**: every later run is skipped until a person has looked. `GET /breaker` shows the trip (phase, counts, reasons); `POST /breaker/reset` closes it and records the reset. Both need `Authorization: Bearer <ADMIN_TOKEN>`.

**Shopify access:** a Dev Dashboard app in your organization with `read_products` and `write_products`, authenticated with the **client credentials grant**. Tokens last 24 hours and are cached in KV until five minutes before they expire, so the Worker holds no permanent Admin token. (Shopify's expiring-token mandate covers public apps: migrate by 1 January 2027, and non-expiring tokens get 403 from 1 April 2027. Custom and merchant-created apps are outside it, but short-lived tokens are the safer habit anyway.) The sync uses Admin API `2026-10`: variant barcodes are read through `barcodes` (the single `barcode` field is deprecated), and collection membership goes through sources (`collectionAddProducts` is gone).

## 12. Barcode audit: what needs cleaning before Amazon, Google or UCP

Daily at 06:00 UTC, or on demand with `POST /audit` and `Authorization: Bearer <ADMIN_TOKEN>`, the Worker reads every variant in the store. Products matched by `GTIN_EXEMPT_PRODUCT_TYPES` (product type prefixes) or `GTIN_EXEMPT_TAGS` are exempt: with an empty barcode they are correct and counted as `exempt_ok`, not reported. It and writes a run summary to `gtin_audit_runs` and one row per problem to `gtin_audit`. **It only reads Shopify. It never changes a barcode and never makes one up.**

A variant passes if one of its barcodes passes. Otherwise it gets the first issue found:

| Issue | Means | Typical cause |
|---|---|---|
| `missing` | No barcode on a product that should have one | Get the real GTIN from the brand owner or GS1. Products that legitimately have none are exempt (below), not missing |
| `exempt_has_barcode` | An exempt product (made to order or one of a kind) with something in the barcode field, usually the SKU | Clear the field; mark the product as custom (Google Merchant `identifier_exists = no`, Amazon GTIN exemption); send brand + MPN if the maker has a model number |
| `sku_in_barcode` | The barcode is the SKU, or a number built from it (the SKU's leading 5+ digits inside it) | An ERP or WMS item number (SAP material, JDA item) loaded into the barcode field. Checked **first**, because a 7-digit SKU passes the GTIN-8 check digit about one time in ten once a zero is added, and would otherwise look like a GTIN that lost its leading zero |
| `scientific_notation` | `1.23457E+11` | A CSV opened in a spreadsheet: the digits are gone. Re-export from the source with the column as text |
| `not_digits` | Letters, spaces or hyphens | Typed by hand or copied from print |
| `leading_zero_lost` | 7, 11, 12 or 13 digits that are valid once zeros are added back | Stored as a number (SAP, JDA or CSV). The suggestion shows the likely value; confirm it against the source |
| `wrong_length` | Not 8, 12, 13 or 14 digits | Truncated, an internal code, or made up |
| `bad_check_digit` | The last digit doesn't match | Mistyped or made up |
| `placeholder` | All one digit, or a counting run (123456789…) | Filler to get past a required field |
| `restricted_prefix` | UPC number system 2, 4 or 5; EAN 2xx, 98 or 99 | In-store, internal or coupon ranges: **generated inside an ERP or WMS**. Not accepted by Amazon or Google Merchant |
| `not_company_prefix` | Valid, but not under any prefix in `GS1_COMPANY_PREFIXES` | Another brand's product (fine if it is), or a made-up number. For a brand, list your own prefix; for a dropship store, list your suppliers' prefixes |
| `duplicate` | The same GTIN on more than one product | Copy-paste in a CSV, or numbers assigned twice |

**Made-up numbers can pass the check digit.** If barcodes were generated and inserted (for example into JDA through a CSV), many will look valid. The audit catches them by `sku_in_barcode` (numbers built from the item number), range (`restricted_prefix`), pattern (`placeholder`), duplicates, and your company prefix; the last is the strongest check, so set `GS1_COMPANY_PREFIXES`. Only GS1 can confirm a GTIN is licensed (Verified by GS1). The fix is never to generate new numbers: license GTINs from GS1 for your own products, get the real ones from suppliers for theirs, and mark products that have none as such.

**One vendor, several spellings.** The audit also lists vendor names that are probably one vendor: names that differ only in case, punctuation or spacing (`abcDNA` / `abcdna`), and a name whose words start a longer one (`Hawkins` / `Hawkins New York`; `Flo` doesn't start `Flos`). Each group shows every spelling with its number of products, and a `suggested` name: the **shortest** name in the group (`Hawkins`, not `Hawkins New York`), written with **capitals** if any spelling of it has them (`Anke Drechsel` over `anke drechsel`, `abcDNA` over `abcdna`), then the most used. It's stored with the run in `gtin_audit_runs.vendor_names` and returned by `POST /audit`. **Nothing is renamed:** a person picks the canonical name, which may not be the suggestion, then changes the others in Shopify. A split vendor splits one supplier's products across every report and channel feed.

## 10. Changing a rule

1. Change the Rust type (`src/fields.rs`, `src/gtin.rs`, `src/content.rs`, `src/joins.rs`, `src/form.rs`, `src/shopify.rs` or `src/audit.rs`) and its test in `tests/`.
2. Make the same change in the Xano endpoint, so the two never disagree.
3. Update the onboarding form's attributes or script (Gate 1), so the form doesn't accept what the Worker refuses.
4. Run `cargo test`, and test the Xano endpoint with one passing and one failing value.
5. Update this file.

## 13. Data shape example: a store migrated from SAP through a JDA CSV

The shapes below come from a real read-only audit of 4,545 variants, 2 December 2026. The store's handmade one-of-a-kind rugs (`Rugs`) and made-to-order pieces (`Custom Order`) never had GTINs. The values are anonymised but keep their exact shape: same lengths, same way the barcode was built from the SKU. GS1's own example company prefix, `0614141`, stands in for the store's.

| What the barcode field held | Shape (anonymised example) | Issue | Variants |
|---|---|---|---|
| Nothing | `""` | `missing` | 3,264 |
| The SKU itself: a 6- or 7-digit SAP/JDA item number | SKU `2468136`, barcode `2468136` | `sku_in_barcode` | 1,241 in total |
| Made-to-order upholstery from McCreary, which supplies several dropship stores. In the store the vendor field showed the store's own label and the names were invented, so neither points back to McCreary. SKU = 7-digit number + invented name + fabric. Barcode = two zeros, the 7 digits, one more digit; the same value on every fabric variant | SKUs `2468135_ARLO_MOSS`, `2468135_ARLO_STONE`, `2468135_ARLO_DOVE`, all with barcode `0024681351` | `sku_in_barcode` | (included above) |
| The same kind of item, barcode = model number plus one digit | SKU `1357924_ARLO_CEMENT`, barcode `13579245` | `sku_in_barcode` | (included above) |
| Another length | | `wrong_length` | 1 |
| A real GTIN-12: the dropship vendor Hawkins's own, all under Hawkins's company prefix | `0614141xxxxx` (GTIN-13 view `0614141…`) | none | **39 usable** |

Run again with `GTIN_EXEMPT_PRODUCT_TYPES=Rugs` and `GTIN_EXEMPT_TAGS=Custom Order`:

| | Variants |
|---|---|
| Exempt and correct (empty barcode) | 764 |
| `exempt_has_barcode`: rugs and made-to-order pieces with the SKU in the barcode field. Clear the field; no GTIN to find | 1,197 |
| `missing`: the real gap, products from brands that assign GTINs | 2,500 |
| `sku_in_barcode` on products that should have a GTIN | 44 |
| `wrong_length` | 1 |
| Usable GTINs | 39 |

What the shapes show:

- **The barcode field was used for the item number.** That's the usual result of loading an ERP export where the column was mapped to "barcode" because it was the only numeric identifier.
- **Numbers built from the SKU look like GTINs.** `0024681351` is 10 digits, so it fails on length; but a 7-digit SKU such as `2468136`, padded to `02468136`, passes the GTIN-8 check digit. About one 7-digit SKU in ten does, by chance. Before `sku_in_barcode` existed, 112 of them were reported as `leading_zero_lost` with a suggested GTIN; that check now runs first.
- **One value on every fabric variant** breaks the one-GTIN-per-trade-item rule even before format: a stocked item in each colour is its own trade item and needs its own GTIN.
- **The supplier was lost in the migration.** The vendor field held the store's label instead of McCreary, and the product names were invented, so nothing in the record leads back to McCreary's own model numbers. Fix the vendor field to the real supplier first, then map each item to the supplier's model number from its catalogue or price list.
- **Made-to-order pieces usually have no GTIN per fabric at all.** A McCreary piece is a model built in the fabric the customer picks, sold through several dropship stores under each store's label; it isn't a stocked trade item in each fabric. Don't hunt for barcodes or create them: list it with **brand + MPN** (McCreary's model number) where the channel accepts that, or mark it as having no GTIN (Google Merchant `identifier_exists = no`, Amazon's GTIN exemption). Several stores selling the same McCreary model under invented names is exactly where made-up barcodes collide across channels, and where only the supplier's model number ties the listings together.
- **Keep vendor and brand as separate, typed fields, with one canonical name per vendor.** Vendor is who supplies it (McCreary, Flos, Hawkins); brand is the name it's sold under. The same audit run found dropship vendors under more than one name: `Flos` and `flos`, `Hawkins` and `Hawkins New York` (canonical: Hawkins), `abcDNA` and `abcdna`. Each split one supplier's products across every report and feed, and in this run the Hawkins split hid that every usable GTIN came from one vendor.
- **Most missing barcodes were on third-party brands,** whose real GTINs come from the supplier.
- **The 39 valid GTINs were all Hawkins's,** under Hawkins's own company prefix. That is what a dropship listing should carry: the brand owner's GTIN, as the brand owner assigned it. A dropship store usually has no GS1 prefix of its own for these products, so `GS1_COMPANY_PREFIXES` should list the **suppliers'** prefixes (Hawkins's and the others'), not the store's; then a number outside all of them stands out.
