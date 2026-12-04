# EmDash · UIkit · Xano

An [EmDash](https://github.com/emdash-cms/emdash) site (Astro on Cloudflare Workers, D1 for content, R2 for media) built from UIkit blocks. The blocks take their look from a [CRM Sync](https://crm-sync.dev) Brand Studio brand at request time, and two of them read from and write to [Xano](https://www.xano.com). Changing the brand needs no build and no redeploy.

It's the worked example for the [CRM Sync Design System runbook](https://files.ysl150.com/runbooks/design-system/).

## What's in it

| Part | File | What it does |
|---|---|---|
| **Blocks** | `src/components/blocks/` | Hero, heading, text, image and text, cards, banner, tiles, slider, image, video, divider, Shopify product and products, Xano list, Xano form, custom HTML. All plain UIkit (`uk-*`) markup |
| **Page renderer** | `src/components/BlockPage.astro` | Puts each block in a `.crm-brand` wrapper inside one `uk-grid`. A block with its required fields empty renders nothing |
| **Brand stylesheet** | `src/brand-css.ts`, served at `/brand.css` | Fetches `crm-sync.dev/brand/<BRAND_SLUG>/theme.css`, scopes every rule to `.crm-brand` (including inside `@media`), caches it for five minutes. If Brand Studio can't be reached it returns an empty sheet and blocks fall back to plain UIkit |
| **Brand configurator** | `src/pages/design.astro`, at `/design/` | Every UIkit component in the brand theme, with a Customize button that opens Brand Studio |
| **Brand Studio plugin** | `src/plugins/brand-studio/` | A Customize page in the EmDash admin |
| **Xano client** | `src/xano.ts` | Calls Xano directly (`XANO_BASE_URL`) or through your own forwarding service (`XANO_PROXY_URL`). With neither, Xano blocks stay hidden |
| **Xano service plugin** | `src/plugins/xano-service/` | An admin page showing whether the forwarding service is up |
| **Route cache** | `src/route-cache.ts`, `astro.config.mjs` | Pages are cached at the edge (Cloudflare's Workers cache) and purged by tag when EmDash publishes: ISR without a rebuild. Pages with Xano lists are cached for 60 seconds and tagged `xano:<group/path>`; a page whose Xano data failed to load is not cached |
| **Layout** | `src/layouts/Site.astro` | A UIkit navbar from the `primary` menu and a footer. UIkit 3.21.13 from jsDelivr, pinned, with SRI |
| **Webflow publish Worker** (optional, Rust) | `workers/webflow-publish/` | A separate Worker for when products are written in Webflow: turns a signed onboarding-form submission into a draft, and on publish checks every field (GTIN as 14-digit text, images with alt text, allowlisted rich text, category and tag joins), builds the JSON-LD and sends the record and its Shopify join keys to Xano. See its README and PUBLISHING-RULES.md |

## Set up

```bash
npm install
cp .dev.vars.example .dev.vars   # fill in what you use; all values are optional
npm run dev
```

Open http://localhost:4321/_emdash/admin and complete the setup wizard, which applies `seed/seed.json` (block types, a menu and a demo home page).

## Settings

All are `vars` in `wrangler.jsonc` (or `.dev.vars` locally). Empty means off.

| Variable | Use |
|---|---|
| `BRAND_SLUG` | The Brand Studio brand to style the blocks from |
| `XANO_BASE_URL` | Your Xano instance, for example `https://x123-abcd-ef45.n7.xano.io`. An endpoint `group/path` is called as `/api:group/path` |
| `XANO_PROXY_URL` | Instead of the above: a service that forwards `/xano/group/path` to Xano, allowlists endpoints and verifies Turnstile. A service binding named `XANO` is used for server-side calls if set |
| `TURNSTILE_SITEKEY` | Cloudflare Turnstile site key (public) |
| `TURNSTILE_ENDPOINTS` | Comma-separated `group/path` endpoints whose forms show the widget |
| `NOINDEX` | `true` to send `X-Robots-Tag: noindex` on every response, for preview copies |

## Security notes

- **Verify Turnstile on the server.** The form sends the token as `cf-turnstile-response`. Your forwarding service, or the Xano function behind the endpoint, must check it with [Siteverify](https://developers.cloudflare.com/turnstile/get-started/server-side-validation/). The widget alone stops nothing.
- **Direct Xano calls are public.** With `XANO_BASE_URL`, the browser posts forms straight to Xano, so the endpoint is reachable by anyone. Give those endpoints their own input validation and rate limits in Xano, or use a forwarding service that allowlists them.
- **List endpoints are read on the server** and rendered as text; HTML in Xano fields is escaped.
- **A cached page goes to every visitor.** Xano lists are loaded before the page renders; if one fails, the page is served uncached and the error goes to Workers Logs, never into the HTML. Signed-in editors and `_preview` links are never cached (EmDash opts them out). Don't read cookies or `Authorization` in a page that calls `Astro.cache.set`; as a backstop, `src/middleware.ts` refuses to cache any request with an `Authorization` header or any response that sets a cookie.
- **Links from Xano are checked.** A Xano list's link field is used only if it is `http(s)`, `mailto` or a same-site path; `javascript:` and `data:` links are dropped.
- **`/brand.css?refresh=1`** skips the five-minute cache. It's public; put it behind Cloudflare rate limiting on a busy site.

## Deploy

```bash
npx wrangler login
npm run deploy
```

The first deploy creates the D1 database and R2 bucket named in `wrangler.jsonc`.

## Licence

MIT. Parts are derived from the EmDash marketing template (MIT, Cloudflare Inc.).
