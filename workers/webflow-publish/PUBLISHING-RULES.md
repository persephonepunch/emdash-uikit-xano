# Publishing rules: Webflow → Rust Worker → Xano

Every check an item passes between **Publish** in Webflow and a row in Xano. Each field rule runs twice: in the Rust Worker when the JSON is parsed, and again in Xano before anything is stored. A value that breaks a rule is **rejected, never corrected**: no lowercasing, trimming or guessing on the way in. The one change made is GS1's own rule: a valid 8-, 12- or 13-digit GTIN is padded to 14 digits with leading zeros.

Checked against the code in this folder and the live Xano endpoint, 1 December 2026.

## The gates, in order

| Gate | Where | What it does | Can it be bypassed? |
|---|---|---|---|
| **Gate 1: browser** | The onboarding form (`pattern=`, `maxlength`, a check-digit script) | Stops a person typing a bad value before submit | **Yes.** It helps the person typing; it protects nothing |
| **Gate 4: request** | Worker, then Xano | Signature and timestamp from Webflow; the Worker's token at Xano | No |
| **Gate 5: data shape** | Rust types in the Worker | Every field rule, when the JSON is parsed | No |
| **Gate 5 again** | Xano endpoint | The same rules, before anything is stored; every call logged | No |

Gate numbers follow the Gate 1–8 model in the [AI security middleware runbook](https://files.ysl150.com/runbooks/ai-security-middleware/). The same regex appears at Gate 1 and Gate 5, so a value the form accepts is a value the Worker and Xano accept.

## Gate 1: the onboarding form

Put the rules on the form inputs, so people see the problem while typing. In Webflow: select the input, open **Element settings → Custom attributes**, and add each attribute below.

| Input | Type | Attributes |
|---|---|---|
| Name | Text | `required`, `minlength="1"`, `maxlength="256"` |
| Slug | Text | `required`, `maxlength="256"`, `pattern="[a-z0-9]+(-[a-z0-9]+)*"`, `title="Lowercase letters, digits and single hyphens, e.g. blue-mug-12oz"` |
| GTIN | **Text, never Number** | `required`, `inputmode="numeric"`, `autocomplete="off"`, `pattern="[0-9]{8}\|[0-9]{12,14}"`, `title="8, 12, 13 or 14 digits, as printed under the barcode"`, `data-gtin` |

Notes:

- **GTIN as a Text input with `inputmode="numeric"`.** It shows the number keypad on phones but keeps the value as text. A `type="number"` input drops leading zeros and may show `1.2e13`.
- **No `^` or `$` in `pattern`.** The browser anchors the whole value itself. Modern browsers compile `pattern` with the `v` flag, so these patterns avoid characters that need escaping inside `[...]`.
- **A form accepts 8, 12, 13 or 14 digits** because people type what's printed under the barcode. The Worker pads it to 14; Xano only stores 14.
- **The check digit needs a script,** because a regex can't add up digits. Add this to the page's custom code (before `</body>`); it marks the field invalid until the check digit matches:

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

Tested: `gtinOk` gives the expected answer for 9 values (`00012345678905`, `012345678905`, `9506000134352`, `96385074` pass; `12345678905`, a wrong check digit, a letter and empty fail), and the `pattern` values behave the same when compiled the way browsers do (anchored, `v` flag).

**Gate 1 is not a security check.** Anyone can turn off the script, edit the HTML, or post to the endpoint directly. Everything after this point assumes the form was bypassed.

How the form's values reach ingest: today the Worker handles Webflow **Collection** events (an item is published), not form submissions. If the onboarding form should create items directly, the next step is a Worker route for Webflow's `form_submission` webhook, signed the same way, with the same Rust types.

## 1. Who may call (Gate 4: request)

| Check | Where | Rule | If it fails |
|---|---|---|---|
| Webflow signature | Worker | `x-webflow-signature` is the hex HMAC-SHA256 of `{timestamp}:{raw body}` with the webhook's secret, compared in constant time | `401`, not logged |
| Timestamp | Worker | `x-webflow-timestamp` (milliseconds) within 5 minutes of now | `401`, not logged |
| Event shape | Worker | Body is a Webflow event: `triggerType`, `payload.id`, `payload.collectionId` (both 24-hex ids) | `400`, not logged |
| Worker token | Xano | `Authorization: Bearer <token>`; only the token's SHA-256 is stored in Xano, and the token must be at least 32 characters | `403`, not logged |

Calls that fail here aren't logged, because the caller isn't Webflow or the Worker.

## 2. Field rules (Gate 5: data shape, in the Worker and again in Xano)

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
3. Update the onboarding form's `pattern`, `maxlength` or script (Gate 1), so the form doesn't accept what the Worker refuses.
4. Run `cargo test`, and test the Xano endpoint with one passing and one failing value.
5. Update this file.
