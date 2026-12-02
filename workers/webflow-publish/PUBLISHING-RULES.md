# Publishing rules: onboarding form → Webflow → Rust Worker → Xano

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
| `gtin` | **Text, never Number** | `required`, `inputmode="numeric"`, `autocomplete="off"`, `pattern="[0-9]{8}\|[0-9]{12,14}"`, `title="8, 12, 13 or 14 digits, as printed under the barcode"`, `data-gtin` |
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
| `gtin` | Text, never a number. Worker: 8, 12, 13 or 14 digits, padded to 14, check digit. Xano: exactly 14 digits plus the check digit | `Gtin14` | `gtin: must be 14 digits as text` / `gtin: check digit does not match` |
| `lastPublished` → `last_published` | Empty, or ISO 8601 with a time zone | `Option<Timestamp>` | `last_published: ISO 8601 with a time zone` |
| `hero-image` → `hero_image` | **Required.** `{url, alt}`: https URL with a host, at most 2048 characters, no user or password in it, host in `IMAGE_HOSTS`; alt 1 to 250 characters, not only spaces, no control characters | `ImageRef` | `image url: ...` / `image url: host X is not allowed` / `alt: required, 1 to 250 characters, no control characters` |
| `more-images` → `more_images` | Optional, at most 25 (Webflow's multi-image limit), each with the same rules as the hero, **alt required on each** | `Vec<ImageRef>` | `more_images: at most 25` |
| `description` → `description_html` | Optional rich text, at most 20,000 characters. Tags allowed: `p`, `h2`–`h6`, `blockquote`, `ul`, `ol`, `li`, `strong`, `em`, `b`, `i`, `a`, `br`. Attributes allowed: `href` (on `a` only, `https:` or `mailto:`), `target`, `rel`, `id`. No comments, scripts, styles, images, iframes or event handlers | `RichText` | `description: tag <x> is not allowed`, `...attribute x is not allowed`, `...links must be https: or mailto:` |
| `category` | Optional Reference to the Categories Collection; must be a published item that passes its own rules | `Option<WebflowId>` → `CategoryItem` | `category: X is not published` |
| `tags` | Optional Multi-reference to the Tags Collection, at most 25; every one must be a published tag that passes its rules (one bad tag refuses the item, it isn't dropped) | `Vec<WebflowId>` → `TagItem` | `tags: X is not a published tag` |
| Any other field | Refused: the struct denies unknown fields, so a field added in Webflow must be added in code first | `deny_unknown_fields` | `invalid item: unknown field ...` |

Xano checks the same rules again. For rich text, Xano checks the tag allowlist and refuses event handlers, `style`, `src`, `class`, `javascript:` and non-https links; the Worker's check is the stricter one (it also enforces the attribute allowlist).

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

The Worker stores the join keys; it doesn't write to Shopify. Syncing them to Shopify (find the variant by barcode, add the product to the collection by handle, set the tags) is a separate step that reads `webflow_items`.

## 4. JSON-LD

The Worker builds a schema.org `Product` and Xano stores it in `jsonld`:

```json
{
  "@context": "https://schema.org",
  "@type": "Product",
  "name": "Blue mug",
  "gtin14": "00012345678905",
  "image": ["https://cdn.prod.website-files.com/…/mug.jpg", "https://cdn.prod.website-files.com/…/top.jpg"],
  "description": "Hand-thrown & glazed. 12 oz",
  "category": "Mugs"
}
```

- `description` is the rich text as **plain text**: tags removed, common entities decoded, spaces collapsed, at most 5,000 characters.
- `image` takes the URLs, hero first. **Alt text stays on the page's `<img alt>`**; it isn't part of a Product's JSON-LD.
- Xano refuses a `jsonld` that isn't a `Product` or whose `gtin14` differs from the item's GTIN.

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
| `FORM_SEEN` | KV namespace | Submission ids already drafted |

Create every webhook through the API (`POST /v2/sites/{site_id}/webhooks`); dashboard webhooks aren't signed. The `form_submission` webhook can be filtered to the onboarding form by name.

## 9. Not checked, or not yet tested

- **Form uploads:** what Webflow sends for a file-upload input (expected: the file's URL) and which host it's on. Submit the form once and check the refusal reason or the draft before relying on it; add the host to `IMAGE_HOSTS` if needed.
- **Form values as numbers:** Webflow's own example shows a number for a phone field. A GTIN arriving as a number is refused, never guessed; if every submission is refused with `gtin: must be text`, the input isn't a Text input.
- **Live Webflow:** the routes were tested with signed test webhooks against the live Xano endpoint, not yet against a live Webflow site, so creating the draft and reading the live item, category and tags haven't run against Webflow's API.
- **Shopify:** the join keys are stored, not written to Shopify (see section 3).
- **Uniqueness and GS1:** whether a GTIN or slug is unique across items, or registered with GS1.
- **Images inside rich text** are refused (`<img>` isn't allowed); use the hero and more-images fields.
- **Ordering:** an older retried event can arrive after a newer one. `webflow_events` keeps both; compare `last_published`.

## 10. Changing a rule

1. Change the Rust type (`src/fields.rs`, `src/gtin.rs`, `src/content.rs`, `src/joins.rs` or `src/form.rs`) and its test in `tests/`.
2. Make the same change in the Xano endpoint, so the two never disagree.
3. Update the onboarding form's attributes or script (Gate 1), so the form doesn't accept what the Worker refuses.
4. Run `cargo test`, and test the Xano endpoint with one passing and one failing value.
5. Update this file.
