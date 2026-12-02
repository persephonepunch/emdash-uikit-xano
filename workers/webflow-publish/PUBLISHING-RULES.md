# Publishing rules: Webflow → Rust Worker → Xano

Every check an item passes between **Publish** in Webflow and a row in Xano. Each field rule runs twice: in the Rust Worker when the JSON is parsed, and again in Xano before anything is stored. A value that breaks a rule is **rejected, never corrected**: no lowercasing, trimming, padding or guessing on the way in.

Checked against the code in this folder and the live Xano endpoint, 1 December 2026.

## 1. Who may call

| Check | Where | Rule | If it fails |
|---|---|---|---|
| Webflow signature | Worker | `x-webflow-signature` is the hex HMAC-SHA256 of `{timestamp}:{raw body}` with the webhook's secret, compared in constant time | `401`, not logged |
| Timestamp | Worker | `x-webflow-timestamp` (milliseconds) within 5 minutes of now | `401`, not logged |
| Event shape | Worker | Body is a Webflow event: `triggerType`, `payload.id`, `payload.collectionId` (both 24-hex ids) | `400`, not logged |
| Worker token | Xano | `Authorization: Bearer <token>`; only the token's SHA-256 is stored in Xano, and the token must be at least 32 characters | `403`, not logged |

Calls that fail here aren't logged, because the caller isn't Webflow or the Worker.

## 2. Field rules

| Field | Rule | Rust type | Xano check | Error |
|---|---|---|---|---|
| `id` → `webflow_id` | Exactly 24 lowercase hex characters | `WebflowId` | `^[0-9a-f]{24}$`, every event type | `webflow_id: must be 24 lowercase hex characters` |
| `fieldData.name` → `name` | 1 to 256 characters (Unicode characters, not bytes), not only spaces, no control characters (tab, newline and so on) | `Name` | Length, trim check, `[[:cntrl:]]` | `name: 1 to 256 characters, no control characters` |
| `fieldData.slug` → `slug` | `^[a-z0-9]+(-[a-z0-9]+)*$`, 1 to 256 characters. Capitals, spaces, underscores, accents, double or edge hyphens are refused | `Slug` | Same pattern and length; not lowercased | `slug: lowercase letters, digits and single hyphens, 1 to 256 characters` |
| `fieldData.gtin` → `gtin` | Text, never a JSON number. Worker: digits only, length 8, 12, 13 or 14, padded to 14 on the left, check digit verified. Xano: exactly 14 digits plus the check digit | `Gtin14` | `^[0-9]{14}$`, then the mod-10 check digit | `gtin: must be 14 digits as text` / `gtin: check digit does not match` |
| `lastPublished` → `last_published` | Empty (never published), or ISO 8601 with a time zone: `YYYY-MM-DDTHH:MM:SS(.fraction)?(Z\|±HH:MM)` with valid month, day, hour and minute | `Option<Timestamp>` | Same pattern | `last_published: ISO 8601 with a time zone` |
| Any other field | Not allowed: the item struct refuses unknown fields | `deny_unknown_fields` | Not sent | `invalid item: unknown field ...` |

Rules run in this order in Xano, and the first one that fails is the reason logged: type, `webflow_id`, name, slug, `last_published`, GTIN.

### Worked GTIN examples

| Input | Worker | Xano |
|---|---|---|
| `"00012345678905"` | Accepted | Stored as `00012345678905` |
| `"012345678905"` (UPC-A) | Padded to `00012345678905` | Stored |
| `"12345678905"` (zeros stripped, 11 digits) | Refused | Refused |
| `12345678905` (JSON number) | Refused | Refused |
| `"00012345678904"` (wrong check digit) | Refused | Refused |

## 3. Event types

| Webflow trigger | Worker sends `type` | Xano does |
|---|---|---|
| `collection_item_published` | `published`, after reading the live item from `GET /v2/collections/{c}/items/{i}/live` | All field rules; upsert `webflow_items` by `webflow_id` |
| `collection_item_unpublished`, `collection_item_deleted` | `unpublished` | `webflow_id` rule; marks the row unpublished (the row is kept) |
| Item fails a Rust type | `refused`, with the reason | `webflow_id` rule; logs the refusal, stores nothing |
| Anything else | Nothing | |

The Worker reads the **live** item from Webflow's API rather than trusting the webhook body.

## 4. What Webflow is told

| Worker answer | When | Counts as a failed delivery in Webflow |
|---|---|---|
| `200` | Xano stored the item or the removal | No |
| `400` | The body isn't a Webflow event | Yes |
| `401` | Bad signature or stale timestamp | Yes |
| `422` | Refused by the Rust types (logged in Xano first) or by Xano (Xano `400`, logged) | Yes. If Webflow retries, each retry is refused and logged again until the item is fixed |
| `502` | Webflow's API failed, or Xano answered `403`, `429`, `5xx` or was unreachable | Yes |

A failure is never reported to Webflow as success, so it shows in Webflow's webhook delivery log and any retry Webflow makes reaches the Worker again.

## 5. What is kept

| Table | Holds | Written when |
|---|---|---|
| `webflow_items` | Current state: one row per item, `published` or `unpublished` | Only when every rule passes |
| `webflow_events` | History, append-only, never edited: `event_type`, `outcome` (`stored` or `refused`), `reason`, `refused_by` (`worker` or `xano`), the GTIN as received, a SHA-256 of name, slug, GTIN and `last_published`, the idempotency key | Every call that passes the Worker token check, **before** any error is returned |

Each request carries `idempotency-key: webflow:{item}:{published|unpublished|refused}`.

## 6. Setting up the Webflow Collection

- **GTIN field: Plain text,** never Number. A Number field drops leading zeros before the Worker sees the value.
- **Slug:** Webflow's own slug field. Edit slugs to lowercase letters, digits and hyphens; anything else will be refused.
- **Field slugs** must match `ProductFields` in `src/webhook.rs` (`name`, `slug`, `gtin`). Adding a field to the Collection without adding it to `ProductFields` makes every publish fail with `unknown field`, which is deliberate: the schema changes in code first.
- **Create the webhooks through the API** (`POST /v2/sites/{site_id}/webhooks`). Webhooks created in the dashboard aren't signed and every call will get a `401`.

## 7. Not checked

- Whether the GTIN belongs to your GS1 company prefix, or is registered with GS1.
- Whether a slug or GTIN is unique across items (`webflow_id` is unique; GTIN is indexed, not unique).
- The content of rich-text or other fields (they aren't in `ProductFields`, so they're refused).
- Ordering: a retried older event can arrive after a newer one. `webflow_events` keeps both; compare `last_published` when it matters.

## 8. Changing a rule

1. Change the Rust type in `src/fields.rs` or `src/gtin.rs` and its test in `tests/`.
2. Make the same change in the Xano endpoint, so the two never disagree.
3. Run `cargo test`, and test the Xano endpoint with one passing and one failing value.
4. Update this file.
